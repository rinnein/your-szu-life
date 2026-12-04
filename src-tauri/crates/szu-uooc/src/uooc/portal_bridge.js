// 注入到 UOOC 官网答卷页（AngularJS `exam.do.controller as vm`）的桥接脚本。
// 只做两件事：
//   1) 页面就绪后包装 `vm.commitTask`（官网「提交试卷」按钮的处理器）：用户点击提交时，
//      先触发官网端的保存草稿（保证提交用的是页面当前顺序/答案），并快照当前作答，
//      供 Rust 侧立即回传软件侧同步；
//   2) 暴露 read/ready/takeSync 给 Rust 通过 eval / eval_with_callback 调用。
// 不做答案回填、不代替用户点击提交，避免题序/匹配错位导致提交与题库不一致。
(function () {
  if (window.__SZU_UOOC_EXAM__) return;

  function getScope() {
    try {
      if (!window.angular) return null;
      var el = document.querySelector('[ng-controller="exam.do.controller"]');
      if (!el) return null;
      var scope = window.angular.element(el).scope();
      return scope && scope.vm ? scope : null;
    } catch (e) {
      return null;
    }
  }

  function readOne(q, out) {
    var ans = (q.student_answer || []).map(String);
    if (
      (q.type == 10 || q.type == 20 || q.type == 11) &&
      ans.length === 0
    ) {
      ans = (q.options || [])
        .filter(function (o) {
          return o.checked;
        })
        .map(function (o) {
          return String(o.key);
        });
    }
    if (ans.length) out[String(q.id)] = ans;
  }

  function read() {
    var scope = getScope();
    if (!scope) return null;
    var out = {};
    (scope.vm.questions || []).forEach(function (group) {
      (group.items || []).forEach(function (q) {
        if (String(q.type) === '50') {
          (q.subList || []).forEach(function (sub) {
            readOne(sub, out);
          });
        } else {
          readOne(q, out);
        }
      });
    });
    return out;
  }

  var syncPayload = null;

  // 包住「提交试卷」处理器：先保存草稿（官网自己的顺序/答案），再快照作答供软件侧同步，
  // 最后走官网原本的提交确认（含验证码）。
  function installSubmitHook() {
    var scope = getScope();
    if (!scope || !scope.vm || scope.vm.__szuSubmitHooked) return false;
    var vm = scope.vm;
    var original = vm.commitTask;
    if (typeof original !== 'function') return false;
    vm.commitTask = function () {
      try {
        // 先把页面当前的作答按官网顺序存为草稿，确保提交的答案与保存/题库一致。
        if (typeof vm.saveTask === 'function') vm.saveTask();
      } catch (e) {
        /* ignore */
      }
      try {
        syncPayload = read();
      } catch (e) {
        /* ignore */
      }
      return original.apply(vm, arguments);
    };
    vm.__szuSubmitHooked = true;
    return true;
  }

  // 反复尝试安装钩子，直到控制器与 vm 就绪。
  var installer = setInterval(function () {
    if (installSubmitHook()) clearInterval(installer);
  }, 500);

  window.__SZU_UOOC_EXAM__ = {
    ready: function () {
      var scope = getScope();
      return !!(scope && scope.vm.questions && scope.vm.questions.length > 0);
    },
    read: read,
    // 取走「点击提交时的作答快照」，取后清空，避免重复推送。
    takeSync: function () {
      if (syncPayload == null) return null;
      var payload = syncPayload;
      syncPayload = null;
      return payload;
    },
  };
})();
