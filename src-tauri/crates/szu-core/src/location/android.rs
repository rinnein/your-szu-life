//! Android 原生 GPS 定位桥：`LocationBridge.kt` 的 Rust 侧封装。

use super::CurrentLocation;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;

const BRIDGE_CLASS: &str = "in.rinne.your_szu_life.LocationBridge";
const GPS_FIX_TIMEOUT_MS: i64 = 15_000;
const REQUEST_WAIT_TIMEOUT: Duration = Duration::from_secs(60);

static REQUEST_TX: Mutex<Option<oneshot::Sender<(String, String)>>> = Mutex::new(None);

fn with_bridge<T>(
    callback: impl FnOnce(&mut jni::JNIEnv<'_>, jni::objects::JClass<'_>) -> Result<T, String>,
) -> Result<T, String> {
    use jni::{objects::JValue, JavaVM};

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let context = ndk_context::android_context();
        let vm =
            unsafe { JavaVM::from_raw(context.vm().cast()) }.map_err(|error| error.to_string())?;
        let mut environment = vm
            .attach_current_thread()
            .map_err(|error| error.to_string())?;

        let context_object = unsafe { jni::objects::JObject::from_raw(context.context().cast()) };
        let class_loader = environment
            .call_method(
                &context_object,
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )
            .map_err(|error| error.to_string())?
            .l()
            .map_err(|error| error.to_string())?;
        let class_name = environment
            .new_string(BRIDGE_CLASS)
            .map_err(|error| error.to_string())?;
        let class = environment
            .call_method(
                &class_loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&class_name)],
            )
            .map_err(|error| error.to_string())?
            .l()
            .map_err(|error| error.to_string())?;
        let class = jni::objects::JClass::from(class);
        let result = callback(&mut environment, class);
        std::mem::forget(context_object);
        result
    }));
    match result {
        Ok(result) => result,
        Err(_) => Err("Android 定位桥接调用异常".to_owned()),
    }
}

fn call_request_location(timeout_ms: i64) -> Result<(), String> {
    with_bridge(|environment, class| {
        environment
            .call_static_method(
                class,
                "requestCurrentLocation",
                "(J)V",
                &[jni::objects::JValue::Long(timeout_ms)],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    })
}

pub(super) async fn current_location() -> Result<CurrentLocation, String> {
    let (tx, rx) = oneshot::channel();
    {
        let mut guard = REQUEST_TX.lock().unwrap();
        if guard.is_some() {
            return Err("正在定位中，请稍候".to_string());
        }
        *guard = Some(tx);
    }
    if let Err(error) = call_request_location(GPS_FIX_TIMEOUT_MS) {
        let _ = REQUEST_TX.lock().unwrap().take();
        return Err(error);
    }
    let outcome = tokio::time::timeout(REQUEST_WAIT_TIMEOUT, rx).await;
    let (status, payload) = match outcome {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => {
            let _ = REQUEST_TX.lock().unwrap().take();
            return Err("定位请求已取消".to_string());
        }
        Err(_) => {
            let _ = REQUEST_TX.lock().unwrap().take();
            return Err("等待定位结果超时".to_string());
        }
    };
    match status.as_str() {
        "ok" => super::parse_native_location(&payload),
        _ => Err(if payload.is_empty() {
            "定位失败".to_string()
        } else {
            payload
        }),
    }
}

#[no_mangle]
pub extern "system" fn Java_in_rinne_your_1szu_1life_LocationBridge_nativeLocationResult(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    status: jni::objects::JString,
    payload: jni::objects::JString,
) {
    let status: String = env
        .get_string(&status)
        .map(|text| text.into())
        .unwrap_or_default();
    let payload: String = env
        .get_string(&payload)
        .map(|text| text.into())
        .unwrap_or_default();
    if let Some(sender) = REQUEST_TX.lock().unwrap().take() {
        let _ = sender.send((status, payload));
    }
}
