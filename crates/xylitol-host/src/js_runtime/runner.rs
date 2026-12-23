//! 一次性 OS 线程沙箱执行器与异步宿主桥接事件循环。

use super::convert::{ConvertError, ConvertLimits, js_to_json, json_to_js, sandbox_error_from_js};
use super::{
    ABORT_CANCELLED, ABORT_NONE, ABORT_TIMEOUT, BoundedOutput, JsRunOutcome, SandboxAbort,
    SandboxConfig, SandboxError, SandboxHost, abort_from_signal, interrupt_error,
};
use async_trait::async_trait;
use quickjs_oxide::engine::api::core::{
    Context, EvalOptions, HeapLimits, InterruptHandle, JsString, ObjectRef,
    OrdinaryPropertyDescriptor, PromiseCapability, PromiseState, PropertyKey, Runtime,
    RuntimeError, RuntimeOptions, Scope, Value, declare_thread_stack,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// 注入到 JS 全局的命名空间与方法名；方法名可含 `.` 构造嵌套对象。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeNamespace {
    pub name: String,
    pub methods: Vec<String>,
}

impl BridgeNamespace {
    pub fn new(
        name: impl Into<String>,
        methods: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            name: name.into(),
            methods: methods.into_iter().map(Into::into).collect(),
        }
    }
}

/// 桥接调用错误：以结构化 JSON 对象拒绝 JS Promise。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl BridgeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        map.insert("code".into(), serde_json::Value::String(self.code.clone()));
        map.insert(
            "message".into(),
            serde_json::Value::String(self.message.clone()),
        );
        match &self.details {
            Some(serde_json::Value::Object(details)) => {
                for (key, value) in details {
                    map.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            Some(details) => {
                map.insert("details".into(), details.clone());
            }
            None => {}
        }
        serde_json::Value::Object(map)
    }
}

/// Tokio 侧桥接调度器：声明注入命名空间并并发处理 JS 调用。
#[async_trait]
pub trait SandboxBridge: Send + Sync + 'static {
    fn namespaces(&self) -> Vec<BridgeNamespace>;

    async fn call(
        &self,
        namespace: &str,
        method: &str,
        arguments: serde_json::Value,
        cancel: CancellationToken,
    ) -> Result<serde_json::Value, BridgeError>;
}

/// 无桥接命名空间的默认桥（纯计算脚本使用）。
pub struct NoBridge;

#[async_trait]
impl SandboxBridge for NoBridge {
    fn namespaces(&self) -> Vec<BridgeNamespace> {
        Vec::new()
    }

    async fn call(
        &self,
        namespace: &str,
        method: &str,
        _arguments: serde_json::Value,
        _cancel: CancellationToken,
    ) -> Result<serde_json::Value, BridgeError> {
        Err(BridgeError::new(
            "BRIDGE_UNAVAILABLE",
            format!("host bridge has no method `{namespace}.{method}`"),
        ))
    }
}

struct BridgeCallRequest {
    call_id: u64,
    namespace: String,
    method: String,
    arguments: serde_json::Value,
}

enum BridgeReply {
    Resolve {
        call_id: u64,
        value: serde_json::Value,
    },
    Reject {
        call_id: u64,
        error: BridgeError,
    },
}

struct ThreadOutcome {
    result: Result<serde_json::Value, SandboxError>,
    abort: Option<SandboxAbort>,
    output: String,
    output_truncated: bool,
}

/// 在一次全新 OS 线程与全新 `Runtime` 中执行脚本；返回结构化结果而非宿主错误。
pub async fn run_script(
    config: SandboxConfig,
    code: &str,
    bridge: Arc<dyn SandboxBridge>,
    cancel: CancellationToken,
) -> JsRunOutcome {
    let started = Instant::now();
    let run_cancel = cancel.child_token();
    let namespaces = bridge.namespaces();
    let (request_tx, mut request_rx) = mpsc::unbounded_channel::<BridgeCallRequest>();
    let (response_tx, response_rx) = std::sync::mpsc::channel::<BridgeReply>();
    let (result_tx, mut result_rx) = mpsc::unbounded_channel::<BridgeReply>();
    let (interrupt_tx, interrupt_rx) = oneshot::channel::<InterruptHandle>();
    let abort_signal = Arc::new(AtomicU8::new(ABORT_NONE));

    let thread_config = config.clone();
    let thread_code = code.to_owned();
    let thread_cancel = cancel.clone();
    let thread_abort = Arc::clone(&abort_signal);
    let join_handle = match std::thread::Builder::new()
        .name("xylitol-js".into())
        .stack_size(config.stack_bytes)
        .spawn(move || {
            declare_thread_stack(thread_config.stack_bytes);
            run_js_thread(
                thread_config,
                thread_code,
                namespaces,
                request_tx,
                response_rx,
                interrupt_tx,
                thread_cancel,
                thread_abort,
            )
        }) {
        Ok(handle) => handle,
        Err(error) => {
            run_cancel.cancel();
            return JsRunOutcome::error(SandboxError::new(
                "SANDBOX_SPAWN_FAILED",
                format!("failed to spawn javascript sandbox thread: {error}"),
            ));
        }
    };

    let host_bridge = Arc::clone(&bridge);
    let host_cancel = cancel.clone();
    let host_run_cancel = run_cancel.clone();
    let host_abort = Arc::clone(&abort_signal);
    let host_config = config.clone();
    let host_task = tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + host_config.timeout;
        let timeout = tokio::time::sleep_until(deadline);
        tokio::pin!(timeout);
        let interrupt_handle = match interrupt_rx.await {
            Ok(handle) => handle,
            Err(_) => {
                host_run_cancel.cancel();
                return;
            }
        };
        if host_cancel.is_cancelled() {
            host_abort.store(ABORT_CANCELLED, Ordering::Release);
            host_run_cancel.cancel();
            interrupt_handle.interrupt();
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            host_abort.store(ABORT_TIMEOUT, Ordering::Release);
            host_run_cancel.cancel();
            interrupt_handle.interrupt();
            return;
        }
        let mut response_tx = Some(response_tx);
        let mut result_tx = Some(result_tx);
        loop {
            tokio::select! {
                _ = host_cancel.cancelled() => {
                    host_abort.store(ABORT_CANCELLED, Ordering::Release);
                    host_run_cancel.cancel();
                    interrupt_handle.interrupt();
                    break;
                }
                _ = &mut timeout => {
                    host_abort.store(ABORT_TIMEOUT, Ordering::Release);
                    host_run_cancel.cancel();
                    interrupt_handle.interrupt();
                    break;
                }
                request = request_rx.recv() => {
                    match request {
                        Some(request) => {
                            let bridge = Arc::clone(&host_bridge);
                            let tx = result_tx.as_ref().expect("result sender alive").clone();
                            let call_cancel = host_run_cancel.clone();
                            tokio::spawn(async move {
                                let reply = match bridge
                                    .call(
                                        &request.namespace,
                                        &request.method,
                                        request.arguments,
                                        call_cancel,
                                    )
                                    .await
                                {
                                    Ok(value) => BridgeReply::Resolve {
                                        call_id: request.call_id,
                                        value,
                                    },
                                    Err(error) => BridgeReply::Reject {
                                        call_id: request.call_id,
                                        error,
                                    },
                                };
                                let _ = tx.send(reply);
                            });
                        }
                        None => {
                            host_run_cancel.cancel();
                            break;
                        }
                    }
                }
                reply = result_rx.recv() => {
                    if let Some(reply) = reply
                        && let Some(tx) = response_tx.as_ref()
                        && tx.send(reply).is_err()
                    {
                        break;
                    }
                }
            }
        }
        host_run_cancel.cancel();
        drop(response_tx.take());
        drop(result_tx.take());
    });

    let joined = tokio::task::spawn_blocking(move || join_handle.join()).await;
    let _ = host_task.await;
    run_cancel.cancel();
    let duration_ms = started.elapsed().as_millis() as u64;
    match joined {
        Ok(Ok(outcome)) => JsRunOutcome {
            result: outcome.result,
            abort: outcome.abort,
            duration_ms,
            output: outcome.output,
            output_truncated: outcome.output_truncated,
        },
        Ok(Err(_)) => JsRunOutcome {
            result: Err(SandboxError::new(
                "SANDBOX_THREAD_PANICKED",
                "javascript sandbox thread panicked",
            )),
            abort: None,
            duration_ms,
            output: String::new(),
            output_truncated: false,
        },
        Err(_) => JsRunOutcome {
            result: Err(SandboxError::new(
                "SANDBOX_JOIN_FAILED",
                "failed to join javascript sandbox thread",
            )),
            abort: None,
            duration_ms,
            output: String::new(),
            output_truncated: false,
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn run_js_thread(
    config: SandboxConfig,
    code: String,
    namespaces: Vec<BridgeNamespace>,
    request_tx: mpsc::UnboundedSender<BridgeCallRequest>,
    response_rx: std::sync::mpsc::Receiver<BridgeReply>,
    interrupt_tx: oneshot::Sender<InterruptHandle>,
    cancel: CancellationToken,
    abort_signal: Arc<AtomicU8>,
) -> ThreadOutcome {
    let started = Instant::now();
    let output = BoundedOutput::new(config.max_output_bytes);
    let deadline = started + config.timeout;
    let host = SandboxHost::new(deadline, Arc::clone(&abort_signal), output.clone());
    let options = RuntimeOptions {
        heap: HeapLimits {
            max_bytes: config.heap_bytes,
        },
        stack_limit: config.stack_limit,
        native_depth_limit: config.native_depth_limit,
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(host, options);
    let _ = interrupt_tx.send(runtime.interrupt_handle());
    let mut context = runtime.context();
    let limits = ConvertLimits {
        max_depth: config.max_json_depth,
        max_bytes: config.max_json_bytes,
    };
    let pending: Rc<RefCell<HashMap<u64, PromiseCapability>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let call_counter = Rc::new(Cell::new(0u64));
    if config.expose_console
        && let Err(error) = inject_console(&context, &output)
    {
        return finish_error(error, None, &output);
    }
    if let Err(error) = inject_bridge(
        &context,
        &namespaces,
        &pending,
        &call_counter,
        &request_tx,
        &limits,
    ) {
        return finish_error(error, None, &output);
    }
    let source = format!("(async () => {{ {code}\n}})()");
    let eval_options = EvalOptions::new(config.filename.clone()).transient();
    match context.eval_with_options(&source, &eval_options) {
        Ok(Value::Object(top_promise)) => drive_top_promise(
            &runtime,
            &mut context,
            &top_promise,
            &pending,
            &response_rx,
            &limits,
            &abort_signal,
            &cancel,
            &output,
        ),
        Ok(value) => match js_to_json(&mut context, &value, &limits) {
            Ok(json) => finish_ok(json, None, &output),
            Err(ConvertError::Interrupted) => {
                let abort = current_abort(&abort_signal, &cancel);
                finish_error(interrupt_error(abort), Some(abort), &output)
            }
            Err(error) => finish_error(error.to_sandbox_error(), None, &output),
        },
        Err(error) => outcome_from_runtime_error(
            &mut context,
            error,
            &limits,
            &abort_signal,
            &cancel,
            &output,
        ),
    }
}

#[allow(clippy::result_large_err)]
fn inject_console(context: &Context, output: &BoundedOutput) -> Result<(), SandboxError> {
    let console = context.new_object().map_err(engine_error)?;
    let mut frozen_objects = vec![console.clone()];
    for method in ["log", "warn", "error"] {
        let output = output.clone();
        let callable = context
            .define_function(&console, method, 0, move |scope: &mut Scope<'_>| {
                let argc = scope.argc();
                let mut line = String::new();
                for index in 0..argc {
                    if index > 0 {
                        line.push(' ');
                    }
                    let value = scope.arg(index);
                    let text = scope.to_js_string(&value)?;
                    line.push_str(&text.to_utf8_lossy());
                }
                line.push('\n');
                output.append(line.as_bytes());
                Ok(Value::Undefined)
            })
            .map_err(engine_error)?;
        frozen_objects.push(callable.as_object().clone());
    }
    for object in &frozen_objects {
        freeze_object(context, object).map_err(engine_error)?;
    }
    let global = context.global_object().map_err(engine_error)?;
    let key = property_key("console")?;
    let descriptor = OrdinaryPropertyDescriptor::data(Value::Object(console), false, false, false);
    if !context
        .define_own_property(&global, &key, &descriptor)
        .map_err(engine_error)?
    {
        return Err(SandboxError::new(
            "CONSOLE_LOCKED",
            "failed to define frozen console",
        ));
    }
    Ok(())
}

#[allow(clippy::result_large_err)]
fn inject_bridge(
    context: &Context,
    namespaces: &[BridgeNamespace],
    pending: &Rc<RefCell<HashMap<u64, PromiseCapability>>>,
    call_counter: &Rc<Cell<u64>>,
    request_tx: &mpsc::UnboundedSender<BridgeCallRequest>,
    limits: &ConvertLimits,
) -> Result<(), SandboxError> {
    let global = context.global_object().map_err(engine_error)?;
    for namespace in namespaces {
        let root = context.new_object().map_err(engine_error)?;
        let mut frozen_objects = vec![root.clone()];
        for method in &namespace.methods {
            let segments: Vec<&str> = method.split('.').collect();
            if segments.is_empty() || segments.iter().any(|segment| segment.is_empty()) {
                return Err(SandboxError::new(
                    "INVALID_BRIDGE_METHOD",
                    format!("invalid bridge method `{method}`"),
                ));
            }
            let mut parent = root.clone();
            for segment in &segments[..segments.len() - 1] {
                let key = property_key(segment)?;
                match context.get_property(&parent, &key).map_err(engine_error)? {
                    Value::Object(child) => parent = child,
                    Value::Undefined => {
                        let child = context.new_object().map_err(engine_error)?;
                        context
                            .set_property(&parent, &key, Value::Object(child.clone()))
                            .map_err(engine_error)?;
                        frozen_objects.push(child.clone());
                        parent = child;
                    }
                    _ => {
                        return Err(SandboxError::new(
                            "BRIDGE_NAMESPACE_CONFLICT",
                            format!(
                                "bridge namespace path `{}` conflicts with a non-object property",
                                namespace.name
                            ),
                        ));
                    }
                }
            }
            let method_name = segments[segments.len() - 1].to_owned();
            let method_path = method.clone();
            let namespace_name = namespace.name.clone();
            let request_tx = request_tx.clone();
            let pending = Rc::clone(pending);
            let call_counter = Rc::clone(call_counter);
            let limits = *limits;
            let callable = context
                .define_function(&parent, &method_name, 1, move |scope: &mut Scope<'_>| {
                    bridge_host_fn(
                        scope,
                        &namespace_name,
                        &method_path,
                        &request_tx,
                        &pending,
                        &call_counter,
                        &limits,
                    )
                })
                .map_err(engine_error)?;
            frozen_objects.push(callable.as_object().clone());
        }
        for object in &frozen_objects {
            freeze_object(context, object).map_err(engine_error)?;
        }
        let namespace_key = property_key(&namespace.name)?;
        let descriptor = OrdinaryPropertyDescriptor::data(Value::Object(root), false, false, false);
        if !context
            .define_own_property(&global, &namespace_key, &descriptor)
            .map_err(engine_error)?
        {
            return Err(SandboxError::new(
                "BRIDGE_NAMESPACE_LOCKED",
                format!("failed to define frozen namespace `{}`", namespace.name),
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bridge_host_fn(
    scope: &mut Scope<'_>,
    namespace: &str,
    method: &str,
    request_tx: &mpsc::UnboundedSender<BridgeCallRequest>,
    pending: &Rc<RefCell<HashMap<u64, PromiseCapability>>>,
    call_counter: &Rc<Cell<u64>>,
    limits: &ConvertLimits,
) -> Result<Value, RuntimeError> {
    let capability = scope.new_promise()?;
    let call_id = {
        let next = call_counter.get().wrapping_add(1).max(1);
        call_counter.set(next);
        next
    };
    match collect_bridge_arguments(scope, limits) {
        Ok(arguments) => {
            let request = BridgeCallRequest {
                call_id,
                namespace: namespace.to_owned(),
                method: method.to_owned(),
                arguments,
            };
            if request_tx.send(request).is_ok() {
                pending.borrow_mut().insert(call_id, capability.clone());
            } else {
                reject_bridge(
                    scope,
                    &capability,
                    "BRIDGE_CLOSED",
                    "host bridge closed",
                    limits,
                );
            }
        }
        Err(error) => {
            let structured = error.to_sandbox_error();
            reject_bridge(
                scope,
                &capability,
                &structured.code,
                &structured.message,
                limits,
            );
        }
    }
    Ok(Value::Object(capability.promise.clone()))
}

fn collect_bridge_arguments(
    scope: &mut Scope<'_>,
    limits: &ConvertLimits,
) -> Result<serde_json::Value, ConvertError> {
    match scope.argc() {
        0 => Ok(serde_json::json!({})),
        1 => {
            let value = scope.arg(0);
            js_to_json(scope, &value, limits)
        }
        argc => {
            let mut items = Vec::with_capacity(argc);
            for index in 0..argc {
                let value = scope.arg(index);
                items.push(js_to_json(scope, &value, limits)?);
            }
            Ok(serde_json::Value::Array(items))
        }
    }
}

fn reject_bridge(
    scope: &mut Scope<'_>,
    capability: &PromiseCapability,
    code: &str,
    message: &str,
    limits: &ConvertLimits,
) {
    let payload = serde_json::json!({ "code": code, "message": message });
    let reason = json_to_js(scope, &payload, limits).unwrap_or(Value::Undefined);
    let _ = capability.reject(scope, reason);
}

#[allow(clippy::result_large_err)]
fn property_key(text: &str) -> Result<PropertyKey, SandboxError> {
    JsString::try_from_utf8(text)
        .map(PropertyKey::from_js_string)
        .map_err(|error| SandboxError::new("INVALID_BRIDGE_NAME", error.to_string()))
}

fn freeze_object(context: &Context, object: &ObjectRef) -> Result<(), RuntimeError> {
    let global = context.global_object()?;
    let object_key = PropertyKey::from_js_string(JsString::from_static("Object"));
    let Value::Object(object_constructor) = context.get_property(&global, &object_key)? else {
        return Err(RuntimeError::Invariant("Object constructor is missing"));
    };
    let freeze_key = PropertyKey::from_js_string(JsString::from_static("freeze"));
    let Value::Object(freeze_value) = context.get_property(&object_constructor, &freeze_key)?
    else {
        return Err(RuntimeError::Invariant("Object.freeze is missing"));
    };
    let freeze = context
        .as_callable(&freeze_value)?
        .ok_or(RuntimeError::Invariant("Object.freeze is not callable"))?;
    context.call(
        &freeze,
        Value::Object(object_constructor),
        &[Value::Object(object.clone())],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn drive_top_promise(
    runtime: &Runtime,
    context: &mut Context,
    top_promise: &ObjectRef,
    pending: &Rc<RefCell<HashMap<u64, PromiseCapability>>>,
    response_rx: &std::sync::mpsc::Receiver<BridgeReply>,
    limits: &ConvertLimits,
    abort_signal: &Arc<AtomicU8>,
    cancel: &CancellationToken,
    output: &BoundedOutput,
) -> ThreadOutcome {
    loop {
        if let Err(error) = runtime.run_jobs() {
            return outcome_from_runtime_error(
                context,
                error,
                limits,
                abort_signal,
                cancel,
                output,
            );
        }
        let snapshot = match runtime.promise_snapshot(top_promise) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => {
                return finish_error(
                    SandboxError::new("SANDBOX_INTERNAL", "top-level value is not a promise"),
                    None,
                    output,
                );
            }
            Err(error) => {
                return outcome_from_runtime_error(
                    context,
                    error,
                    limits,
                    abort_signal,
                    cancel,
                    output,
                );
            }
        };
        match snapshot.state() {
            PromiseState::Pending => {}
            PromiseState::Fulfilled => {
                let value = snapshot.result().clone();
                return match js_to_json(context, &value, limits) {
                    Ok(json) => finish_ok(json, None, output),
                    Err(ConvertError::Interrupted) => {
                        let abort = current_abort(abort_signal, cancel);
                        finish_error(interrupt_error(abort), Some(abort), output)
                    }
                    Err(error) => finish_error(error.to_sandbox_error(), None, output),
                };
            }
            PromiseState::Rejected => {
                let reason = snapshot.result().clone();
                let error = sandbox_error_from_js(context, &reason, limits);
                return finish_error(error, None, output);
            }
        }
        if pending.borrow().is_empty() {
            if runtime.is_job_pending().unwrap_or(false) {
                continue;
            }
            return finish_error(
                SandboxError::new(
                    "PROMISE_NEVER_SETTLES",
                    "top-level promise is pending with no pending host calls",
                ),
                None,
                output,
            );
        }
        if abort_signal.load(Ordering::Acquire) != ABORT_NONE || cancel.is_cancelled() {
            let abort = current_abort(abort_signal, cancel);
            return finish_error(interrupt_error(abort), Some(abort), output);
        }
        match response_rx.recv() {
            Ok(reply) => apply_bridge_reply(context, pending, reply, limits),
            Err(_) => {
                let abort = current_abort(abort_signal, cancel);
                return finish_error(interrupt_error(abort), Some(abort), output);
            }
        }
    }
}

fn apply_bridge_reply(
    context: &mut Context,
    pending: &Rc<RefCell<HashMap<u64, PromiseCapability>>>,
    reply: BridgeReply,
    limits: &ConvertLimits,
) {
    let (call_id, resolved) = match reply {
        BridgeReply::Resolve { call_id, value } => (call_id, Ok(value)),
        BridgeReply::Reject { call_id, error } => (call_id, Err(error)),
    };
    let capability = pending.borrow_mut().remove(&call_id);
    let Some(capability) = capability else {
        return;
    };
    match resolved {
        Ok(value) => match json_to_js(context, &value, limits) {
            Ok(js_value) => {
                let _ = capability.resolve(context, js_value);
            }
            Err(error) => {
                let structured = error.to_sandbox_error();
                reject_capability_with_error(context, &capability, &structured, limits);
            }
        },
        Err(error) => {
            let json = error.to_json();
            let reason = json_to_js(context, &json, limits).unwrap_or(Value::Undefined);
            let _ = capability.reject(context, reason);
        }
    }
}

fn reject_capability_with_error(
    context: &mut Context,
    capability: &PromiseCapability,
    error: &SandboxError,
    limits: &ConvertLimits,
) {
    let payload = serde_json::json!({ "code": error.code, "message": error.message });
    let reason = json_to_js(context, &payload, limits).unwrap_or(Value::Undefined);
    let _ = capability.reject(context, reason);
}

fn current_abort(abort_signal: &Arc<AtomicU8>, cancel: &CancellationToken) -> SandboxAbort {
    abort_from_signal(abort_signal).unwrap_or_else(|| {
        if cancel.is_cancelled() {
            SandboxAbort::Cancelled
        } else {
            SandboxAbort::Timeout
        }
    })
}

fn outcome_from_runtime_error(
    context: &mut Context,
    error: RuntimeError,
    limits: &ConvertLimits,
    abort_signal: &Arc<AtomicU8>,
    cancel: &CancellationToken,
    output: &BoundedOutput,
) -> ThreadOutcome {
    match error {
        RuntimeError::Interrupted => {
            let abort = current_abort(abort_signal, cancel);
            finish_error(interrupt_error(abort), Some(abort), output)
        }
        RuntimeError::Exception(value) => {
            let error = sandbox_error_from_js(context, &value, limits);
            finish_error(error, None, output)
        }
        other => finish_error(engine_error(other), None, output),
    }
}

fn engine_error(error: RuntimeError) -> SandboxError {
    match error {
        RuntimeError::OutOfMemory => {
            SandboxError::new("OUT_OF_MEMORY", "javascript heap limit exceeded")
        }
        RuntimeError::Interrupted => {
            SandboxError::new("INTERRUPTED", "script execution interrupted")
        }
        RuntimeError::Poisoned => {
            SandboxError::new("SANDBOX_POISONED", "javascript runtime is poisoned")
        }
        RuntimeError::Reentered => {
            SandboxError::new("SANDBOX_INTERNAL", "javascript runtime was re-entered")
        }
        RuntimeError::Unsupported(what) => {
            SandboxError::new("UNSUPPORTED", format!("{what} are not supported"))
        }
        RuntimeError::Compile(error) => SandboxError::new("COMPILE_ERROR", error.to_string()),
        RuntimeError::Invariant(what) => {
            SandboxError::new("SANDBOX_INTERNAL", format!("invariant violated: {what}"))
        }
        RuntimeError::Internal(message) => {
            SandboxError::new("SANDBOX_INTERNAL", format!("internal error: {message}"))
        }
        RuntimeError::Exception(value) => {
            SandboxError::new("JS_EXCEPTION", format!("javascript exception: {value:?}"))
        }
    }
}

fn finish_ok(
    value: serde_json::Value,
    abort: Option<SandboxAbort>,
    output: &BoundedOutput,
) -> ThreadOutcome {
    let (output_text, output_truncated) = output.snapshot();
    ThreadOutcome {
        result: Ok(value),
        abort,
        output: output_text,
        output_truncated,
    }
}

fn finish_error(
    error: SandboxError,
    abort: Option<SandboxAbort>,
    output: &BoundedOutput,
) -> ThreadOutcome {
    let (output_text, output_truncated) = output.snapshot();
    ThreadOutcome {
        result: Err(error),
        abort,
        output: output_text,
        output_truncated,
    }
}
