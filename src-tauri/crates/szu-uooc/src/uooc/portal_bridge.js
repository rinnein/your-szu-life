// 注入到 UOOC 官网答卷页（AngularJS `exam.do.controller as vm`）的桥接脚本。
// 只暴露 read/apply/commit/ready/allAnswered，通过 Tauri 的 eval / eval_with_callback
// 由 Rust 侧驱动，不使用远程页面可直接调用的 Tauri IPC，避免扩大远程权限面。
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

  function isFilled(values) {
    if (!values) return false;
    for (var i = 0; i < values.length; i++) {
      if (String(values[i] == null ? '' : values[i]).trim() !== '') return true;
    }
    return false;
  }

  // 单题是否已作答（type 50 是阅读题集合，需各子题都作答）。
  function isComplete(q) {
    if (!q) return false;
    if (String(q.type) === '50') {
      var subs = q.subList || [];
      if (subs.length === 0) return false;
      for (var i = 0; i < subs.length; i++) {
        if (!isComplete(subs[i])) return false;
      }
      return true;
    }
    return isFilled(q.student_answer);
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

  function setEditor(id, value) {
    try {
      var el = document.getElementById(id);
      if (!el) return;
      if (window.UE && window.UE.getEditor) {
        var editor = window.UE.getEditor(id);
        if (editor && editor.setContent) {
          editor.setContent(value);
          return;
        }
      }
      if ('value' in el) el.value = value;
    } catch (e) {
      /* ignore */
    }
  }

  function applyOne(q, values) {
    if (!q || !values) return;
    var type = String(q.type);
    if (type === '50') {
      (q.subList || []).forEach(function (sub) {
        var subValues = values[String(sub.id)];
        if (subValues) applyOne(sub, subValues);
      });
      return;
    }
    var list = (values || []).map(String);
    if (type === '10' || type === '20' || type === '11') {
      var keys = list.map(function (s) {
        return s.trim();
      });
      (q.options || []).forEach(function (o) {
        o.checked = keys.indexOf(String(o.key)) >= 0;
      });
      q.student_answer = keys.slice();
      // 多选的 refreshAnswer 会从真实 DOM 复读：同步设置 input.checked。
      var nodes = document.querySelectorAll('input[name="' + q.id + '"]');
      for (var i = 0; i < nodes.length; i++) {
        nodes[i].checked = keys.indexOf(String(nodes[i].value)) >= 0;
      }
    } else if (type === '30') {
      q.student_answer = list.slice();
      for (var n = 0; n < list.length; n++) {
        setEditor('u' + q.id + n, list[n]);
      }
    } else {
      q.student_answer = list.slice();
      setEditor('u' + q.id, list[0] || '');
    }
    q.checked = isComplete(q);
  }

  function apply(answers) {
    var scope = getScope();
    if (!scope || !answers) return false;
    try {
      (scope.vm.questions || []).forEach(function (group) {
        (group.items || []).forEach(function (q) {
          if (String(q.type) === '50') {
            (q.subList || []).forEach(function (sub) {
              applyOne(sub, answers[String(sub.id)]);
            });
            q.checked = isComplete(q);
          } else {
            applyOne(q, answers[String(q.id)]);
          }
        });
      });
      if (scope.$apply) scope.$apply();
    } catch (e) {
      return false;
    }
    return true;
  }

  function allAnswered() {
    var scope = getScope();
    if (!scope || !scope.vm.questions) return false;
    var ok = true;
    (scope.vm.questions || []).forEach(function (group) {
      (group.items || []).forEach(function (q) {
        if (!isComplete(q)) ok = false;
      });
    });
    return ok;
  }

  // 打开官方提交确认框（含阿里云验证码）；用户完成验证码后自动调用 doCommitTask 真正提交，
  // 用户只需完成验证码。未全部作答时不自动提交，交给用户在页面上处理。
  function commit() {
    var scope = getScope();
    if (!scope) return false;
    try {
      scope.vm.commitTask();
    } catch (e) {
      return false;
    }
    var tries = 0;
    var timer = setInterval(function () {
      tries++;
      var current = getScope();
      if (!current || tries > 600) {
        clearInterval(timer);
        return;
      }
      if (
        current.vcode_params &&
        current.vcode_params.captchaVerifyParam
      ) {
        clearInterval(timer);
        try {
          current.vm.doCommitTask();
        } catch (e) {
          /* ignore */
        }
      }
    }, 500);
    return true;
  }

  window.__SZU_UOOC_EXAM__ = {
    ready: function () {
      var scope = getScope();
      return !!(scope && scope.vm.questions && scope.vm.questions.length > 0);
    },
    read: read,
    apply: apply,
    allAnswered: allAnswered,
    commit: commit,
  };
})();
