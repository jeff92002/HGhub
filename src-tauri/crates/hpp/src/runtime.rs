use crate::{
    model::Meta,
    native::{Logs, Native, QUICKJS_MEMORY_LIMIT},
    network::Network,
    store::{now, Store},
    web_login::{LoginCompletion, LoginRequest, WebLoginProvider},
    wire::Transfer,
    PluginError, Result,
};
use rquickjs::{
    promise::PromiseHookType, Context, Function, Module, Object, Persistent, Runtime,
    Value as JsValue,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

mod guo;
mod result;

const PRELUDE: &str = include_str!("prelude.js");
const PUMP_JOB_LIMIT: usize = 16;
const PUMP_QUANTUM: Duration = Duration::from_millis(2);
const MAX_HOST_OPERATIONS_PER_CALL: usize = 32;
const MAX_HOST_OPERATIONS_PER_PLUGIN: usize = 64;
const MAX_HOST_OPERATION_BYTES_PER_CALL: usize = 64 * 1024 * 1024;
const MAX_HOST_OPERATION_BYTES_PER_PLUGIN: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct HostOperationUsage {
    count: usize,
    bytes: usize,
}

struct HostOperationReservation {
    scope: String,
    bytes: usize,
}

#[derive(Default)]
struct HostOperationBudget {
    operations: HashMap<String, HostOperationReservation>,
    scopes: HashMap<String, HostOperationUsage>,
    total: HostOperationUsage,
}

impl HostOperationBudget {
    fn reserve(&mut self, id: &str, scope: &str, bytes: usize) -> Result<()> {
        if self.operations.contains_key(id) {
            return Err(PluginError::invalid("宿主操作 ID 重複"));
        }
        let scope_usage = self.scopes.get(scope).copied().unwrap_or_default();
        if scope_usage.count >= MAX_HOST_OPERATIONS_PER_CALL
            || self.total.count >= MAX_HOST_OPERATIONS_PER_PLUGIN
        {
            return Err(PluginError::new(
                "RATE_LIMITED",
                "宿主操作數量已達上限",
            ));
        }
        if bytes > MAX_HOST_OPERATION_BYTES_PER_CALL
            || scope_usage.bytes + bytes > MAX_HOST_OPERATION_BYTES_PER_CALL
            || self.total.bytes + bytes > MAX_HOST_OPERATION_BYTES_PER_PLUGIN
        {
            return Err(PluginError::new(
                "RATE_LIMITED",
                "宿主操作資料已達上限",
            ));
        }
        self.operations.insert(
            id.to_string(),
            HostOperationReservation {
                scope: scope.to_string(),
                bytes,
            },
        );
        self.scopes.insert(
            scope.to_string(),
            HostOperationUsage {
                count: scope_usage.count + 1,
                bytes: scope_usage.bytes + bytes,
            },
        );
        self.total.count += 1;
        self.total.bytes += bytes;
        Ok(())
    }

    fn release(&mut self, id: &str) {
        let Some(operation) = self.operations.remove(id) else {
            return;
        };
        self.total.count -= 1;
        self.total.bytes -= operation.bytes;
        let remove_scope = {
            let usage = self
                .scopes
                .get_mut(&operation.scope)
                .expect("host operation scope must exist");
            usage.count -= 1;
            usage.bytes -= operation.bytes;
            usage.count == 0
        };
        if remove_scope {
            self.scopes.remove(&operation.scope);
        }
    }

    fn clear(&mut self) {
        self.operations.clear();
        self.scopes.clear();
        self.total = HostOperationUsage::default();
    }
}

enum HostMessage {
    Request {
        id: String,
        scope: String,
        op: String,
        params: Transfer,
    },
    Abort {
        id: String,
    },
}


type Tokens = Arc<Mutex<HashMap<String, CancellationToken>>>;
#[derive(Clone, Copy)]
struct CallDeadline {
    end: Instant,
    playback: bool,
}

struct Engine {
    api: Persistent<Object<'static>>,
    factory: RefCell<Option<Persistent<Function<'static>>>>,
    context: Context,
    runtime: Runtime,
    native: Rc<RefCell<Native>>,
    outgoing: Rc<RefCell<Vec<HostMessage>>>,
    host_operations: Rc<RefCell<HostOperationBudget>>,
    finished: Rc<RefCell<Vec<(String, Result<Transfer>)>>>,
    slice: Rc<RefCell<Instant>>,
    initialization_deadline: Rc<RefCell<Option<Instant>>>,
    call_deadlines: Rc<RefCell<HashMap<String, CallDeadline>>>,
    shutdown: Arc<AtomicBool>,
    initialized: Cell<bool>,
    disposing: Rc<Cell<bool>>,
    owner: Rc<RefCell<String>>,
    interrupted: Arc<AtomicBool>,
}
impl Engine {
    fn new(logs: Logs, tokens: Tokens, shutdown: Arc<AtomicBool>) -> Result<Self> {
        Self::with_guo(logs, tokens, shutdown, None)
    }
    fn with_guo(logs: Logs, tokens: Tokens, shutdown: Arc<AtomicBool>, io: Option<guo::GuoIo>) -> Result<Self> {
        let runtime = Runtime::new().map_err(|e| PluginError::internal(e.to_string()))?;
        runtime.set_memory_limit(QUICKJS_MEMORY_LIMIT);
        runtime.set_max_stack_size(1024 * 1024);
        let context = Context::full(&runtime).map_err(|e| PluginError::internal(e.to_string()))?;
        let native = Rc::new(RefCell::new(Native::new(logs)));
        let outgoing = Rc::new(RefCell::new(Vec::new()));
        let host_operations = Rc::new(RefCell::new(HostOperationBudget::default()));
        let finished = Rc::new(RefCell::new(Vec::new()));
        let slice = Rc::new(RefCell::new(Instant::now()));
        let initialization_deadline = Rc::new(RefCell::new(None::<Instant>));
        let call_deadlines = Rc::new(RefCell::new(HashMap::<String, CallDeadline>::new()));
        let disposing = Rc::new(Cell::new(false));
        let owner = Rc::new(RefCell::new(String::new()));
        let interrupted = Arc::new(AtomicBool::new(false));
        {
            let slice = slice.clone();
            let initialization_deadline = initialization_deadline.clone();
            let call_deadlines = call_deadlines.clone();
            let shutdown = shutdown.clone();
            let disposing = disposing.clone();
            let owner = owner.clone();
            let interrupted = interrupted.clone();
            let tokens = tokens.clone();
            runtime.set_interrupt_handler(Some(Box::new(move || {
                let active_call_expired = call_deadlines
                    .borrow()
                    .get(owner.borrow().as_str())
                    .is_some_and(|deadline| Instant::now() >= deadline.end);
                let stop = slice.borrow().elapsed() > Duration::from_secs(1)
                    || !disposing.get()
                        && (shutdown.load(Ordering::Relaxed)
                            || initialization_deadline
                                .borrow()
                                .is_some_and(|deadline| Instant::now() >= deadline)
                            || active_call_expired
                            || (!owner.borrow().is_empty() && tokens.lock().unwrap().get(&*owner.borrow()).is_none_or(CancellationToken::is_cancelled)));
                if stop {
                    interrupted.store(true, Ordering::Relaxed);
                }
                stop
            })));
        }
        let api = context
            .with(|ctx| -> rquickjs::Result<Persistent<Object<'static>>> {
                let n = native.clone();
                let io_tokens = tokens.clone();
                let io_deadlines = call_deadlines.clone();
                let io_slice = slice.clone();
                let io_budget = host_operations.clone();
                ctx.globals().set(
                    "__hppSync",
                    Function::new(
                        ctx.clone(),
                        move |op: String, raw: JsValue, scope: String| -> String {
                            let result = result::arguments(raw).and_then(|(params, bytes)| {
                                let Some(operation) = op.strip_prefix("guo.io.") else {
                                    return n.borrow_mut().sync(&op, params, &scope);
                                };
                                let io = io.as_ref().ok_or_else(|| PluginError::new("UNSUPPORTED", "小果模組接口未啟用"))?;
                                let deadline = *io_deadlines.borrow().get(&scope).ok_or_else(PluginError::cancelled)?;
                                if operation == "playlist" && !deadline.playback {
                                    return Err(PluginError::new("UNSUPPORTED", "只有播放解析可讀取 HLS 清單"));
                                }
                                let token = io_tokens.lock().unwrap().get(&scope).cloned().ok_or_else(PluginError::cancelled)?;
                                // Sync calls cannot overlap in this VM. Async bridge IDs are numeric.
                                io_budget.borrow_mut().reserve("guo-sync", &scope, bytes)?;
                                let start = Instant::now();
                                let result = io.run(operation, params, deadline.end, token);
                                // Waiting for I/O consumes the call's wall-clock budget, not its JS CPU slice.
                                *io_slice.borrow_mut() += start.elapsed();
                                io_budget.borrow_mut().release("guo-sync");
                                result
                            });
                            response(result)
                        },
                    )?,
                )?;
                let q = outgoing.clone();
                let host_budget = host_operations.clone();
                ctx.globals().set(
                    "__hppSend",
                    Function::new(
                        ctx.clone(),
                        move |id: String, scope: String, op: String, raw: JsValue| -> String {
                            let result = (|| {
                                let (params, retained) = result::arguments(raw)?;
                                let bytes = id.len() + scope.len() + op.len() + retained;
                                host_budget.borrow_mut().reserve(&id, &scope, bytes)?;
                                q.borrow_mut().push(HostMessage::Request {
                                    id,
                                    scope,
                                    op,
                                    params,
                                });
                                Ok(())
                            })();
                            match result {
                                Ok(()) => String::new(),
                                Err(error) => response(Err(error)),
                            }
                        },
                    )?,
                )?;
                let q = outgoing.clone();
                ctx.globals().set(
                    "__hppAbort",
                    Function::new(ctx.clone(), move |id: String| {
                        q.borrow_mut().push(HostMessage::Abort { id });
                    })?,
                )?;
                let q = finished.clone();
                ctx.globals().set(
                    "__hppFinish",
                    Function::new(ctx.clone(), move |id: String, ok: bool, raw: JsValue| {
                        let result = result::decode(ok, raw);
                        q.borrow_mut().push((id, result));
                    })?,
                )?;
                let api: Object = ctx.eval(PRELUDE)?;
                for name in ["__hppSync", "__hppSend", "__hppAbort", "__hppFinish"] {
                    ctx.globals().remove(name)?;
                }
                Ok(Persistent::save(&ctx, api))
            })
            .map_err(|e| PluginError::internal(format!("宿主前導腳本載入失敗：{e}")))?;
        let active = owner.clone();
        let hook_interrupted = interrupted.clone();
        let hook_api = api.clone();
        runtime.set_promise_hook(Some(Box::new(move |ctx, kind, p, parent| {
            let k = match kind {
                PromiseHookType::Init => 0,
                PromiseHookType::Before => 1,
                PromiseHookType::After => 2,
                PromiseHookType::Resolve => 3,
            };
            let result = (|| -> rquickjs::Result<String> {
                let api = hook_api.clone().restore(&ctx)?;
                let f: Function = api.get("promiseHook")?;
                f.call((k, p, parent))
            })();
            if let Ok(owner) = result {
                if !hook_interrupted.load(Ordering::Relaxed) {
                    if !owner.is_empty() && !tokens.lock().unwrap().contains_key(&owner) {
                        hook_interrupted.store(true, Ordering::Relaxed);
                    }
                    *active.borrow_mut() = owner;
                }
            } else {
                ctx.catch();
            }
        })));
        Ok(Self {
            api,
            factory: RefCell::new(None),
            context,
            runtime,
            native,
            outgoing,
            host_operations,
            finished,
            slice,
            initialization_deadline,
            call_deadlines,
            shutdown,
            initialized: Cell::new(false),
            disposing,
            owner,
            interrupted,
        })
    }
    fn error(&self, e: rquickjs::Error) -> PluginError {
        if !self.disposing.get() && self.shutdown.load(Ordering::Relaxed) {
            return PluginError::cancelled();
        }
        if self.interrupted.load(Ordering::Relaxed) {
            return PluginError::timeout();
        }
        self.context.with(|ctx| {
            let detail = if e.is_exception() {
                let v = ctx.catch();
                format!("{v:?}")
            } else {
                e.to_string()
            };
            let mut err = PluginError::internal("插件執行失敗");
            err.details = Some(json!({"engine":detail}));
            err
        })
    }
    fn inspect(&self, source: &str) -> Result<Meta> {
        let deadline = Instant::now() + Duration::from_secs(5);
        *self.initialization_deadline.borrow_mut() = Some(deadline);
        *self.slice.borrow_mut() = Instant::now();
        let result = (|| {
            let (namespace, promise) = self
                .context
                .with(|ctx| -> rquickjs::Result<_> {
                    let (module, promise) =
                        Module::declare(ctx.clone(), "plugin", source)?.eval()?;
                    Ok((
                        Persistent::save(&ctx, module.namespace()?),
                        Persistent::save(&ctx, promise),
                    ))
                })
                .map_err(|e| self.error(e))?;
            self.wait_initialization::<()>(promise, deadline)?;
            *self.slice.borrow_mut() = Instant::now();
            let meta = self
                .context
                .with(|ctx| -> rquickjs::Result<Result<Meta>> {
                    let ns = namespace.restore(&ctx)?;
                    let keys = ns
                        .keys::<String>()
                        .take(3)
                        .collect::<rquickjs::Result<Vec<_>>>()?;
                    if keys.len() != 2
                        || !keys.iter().any(|k| k == "meta")
                        || !keys.iter().any(|k| k == "default")
                    {
                        return Err(rquickjs::Error::new_from_js_message(
                            "module",
                            "HPP",
                            "只允許 meta 與 default 兩個導出",
                        ));
                    }
                    let factory: Function = ns.get("default")?;
                    let meta: JsValue = ns.get("meta")?;
                    let meta = result::arguments(meta)
                        .and_then(|(value, _)| Meta::parse(value.json()));
                    *self.factory.borrow_mut() = Some(Persistent::save(&ctx, factory));
                    Ok(meta)
                })
                .map_err(|e| self.error(e))??;
            if Instant::now() >= deadline {
                return Err(PluginError::timeout());
            }
            Ok(meta)
        })();
        *self.initialization_deadline.borrow_mut() = None;
        result
    }
    fn wait_initialization<T: for<'js> rquickjs::FromJs<'js>>(
        &self,
        promise: Persistent<rquickjs::Promise<'static>>,
        deadline: Instant,
    ) -> Result<T> {
        loop {
            if self.shutdown.load(Ordering::Relaxed) {
                return Err(PluginError::cancelled());
            }
            if self.interrupted.load(Ordering::Relaxed) || Instant::now() >= deadline {
                return Err(PluginError::timeout());
            }
            let value = self
                .context
                .with(|ctx| promise.clone().restore(&ctx)?.result::<T>().transpose())
                .map_err(|e| self.error(e))?;
            if let Some(value) = value {
                if !self.runtime.is_job_pending() { return Ok(value); }
            }
            self.pump().map_err(|error| {
                if self.shutdown.load(Ordering::Relaxed) {
                    PluginError::cancelled()
                } else {
                    error
                }
            })?;
            if !self.runtime.is_job_pending() {
                // Initialization cannot perform I/O or use timers. Pending pure
                // Promises wait for the deadline without spinning the thread.
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    fn install(
        &self,
        meta: &Meta,
        settings: &Value,
        endpoint: &Value,
        media: &crate::capabilities::MediaCapabilities,
        web_login: bool,
        app_version: &str,
    ) -> Result<Vec<String>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        *self.initialization_deadline.borrow_mut() = Some(deadline);
        *self.slice.borrow_mut() = Instant::now();
        let result = (|| {
            let promise = self.context
            .with(|ctx| -> rquickjs::Result<Persistent<rquickjs::Promise<'static>>> {
                let api = self.api.clone().restore(&ctx)?;
                let install: Function = api.get("install")?;
                let factory = self
                    .factory
                    .borrow()
                    .clone()
                    .ok_or(rquickjs::Error::Unknown)?
                    .restore(&ctx)?;
                let p: rquickjs::Promise = install.call((
                    factory,
                    json!({"meta":meta,"settings":settings,"endpoint":endpoint,"media":media,"webLogin":web_login,"appVersion":app_version})
                        .to_string(),
                ))?;
                Ok(Persistent::save(&ctx, p))
            })
            .map_err(|e| self.error(e))?;
            let value = self.wait_initialization::<String>(promise, deadline)?;
            serde_json::from_str(&value).map_err(|_| PluginError::internal("能力發現失敗"))
        })();
        *self.initialization_deadline.borrow_mut() = None;
        self.initialized.set(result.is_ok());
        result
    }
    fn invoke(
        &self,
        name: &str,
        args: impl for<'js> rquickjs::function::IntoArgs<'js>,
    ) -> Result<()> {
        *self.slice.borrow_mut() = Instant::now();
        self.context
            .with(|ctx| {
                let api = self.api.clone().restore(&ctx)?;
                let f: Function = api.get(name)?;
                f.call::<_, ()>(args)
            })
            .map_err(|e| self.error(e))
    }
    fn set_call_deadline(&self, id: &str, deadline: Option<Instant>) {
        let mut deadlines = self.call_deadlines.borrow_mut();
        if let Some(deadline) = deadline {
            deadlines.insert(id.to_string(), CallDeadline { end: deadline, playback: false });
        } else {
            deadlines.remove(id);
        }
    }
    fn pump(&self) -> Result<()> {
        let started = Instant::now();
        for job in 0..PUMP_JOB_LIMIT {
            if !self.runtime.is_job_pending()
                || !self.finished.borrow().is_empty()
                || self.interrupted.load(Ordering::Relaxed)
                || (job > 0 && started.elapsed() >= PUMP_QUANTUM)
            {
                break;
            }
            *self.slice.borrow_mut() = Instant::now();
            self.runtime.execute_pending_job().map_err(|e| {
                self.initialized.set(false);
                e.0.with(|ctx| {
                    let ex = ctx.catch();
                    let mut error = if self.interrupted.load(Ordering::Relaxed) {
                        PluginError::timeout()
                    } else {
                        PluginError::internal("插件異步任務失敗")
                    };
                    error.details = Some(json!({"engine":format!("{ex:?}")}));
                    error
                })
            })?;
        }
        if self.interrupted.load(Ordering::Relaxed) {
            self.initialized.set(false);
            return Err(PluginError::timeout());
        }
        Ok(())
    }
}

#[cfg(test)]
mod initialization_tests;
#[cfg(test)]
mod host_operation_tests;
#[cfg(test)]
mod lifecycle_tests;
impl Drop for Engine {
    fn drop(&mut self) {
        if self.initialized.get() && !self.interrupted.load(Ordering::Relaxed) {
            self.disposing.set(true);
            if let Err(error) = self.invoke("dispose", ()) {
                self.native.borrow().logs.lock().unwrap().push(
                    "error",
                    "插件卸載通知失敗",
                    "",
                    Some(&json!({"code":error.code,"details":error.details})),
                );
            }
        }
        // Release the hook's persistent JS reference before the runtime is dropped.
        self.runtime.set_promise_hook(None);
    }
}
fn response(r: Result<Transfer>) -> String {
    #[derive(serde::Serialize)]
    #[serde(untagged)]
    enum Reply {
        Success { ok: bool, value: Transfer },
        Failure { ok: bool, error: PluginError },
    }
    let reply = match r {
        Ok(value) => Reply::Success { ok: true, value },
        Err(error) => Reply::Failure { ok: false, error },
    };
    // Serialize bytes straight into the output buffer, without a JSON Value for each byte.
    serde_json::to_string(&reply).expect("host responses contain serializable values")
}

pub fn inspect(source: &str) -> Result<Meta> {
    if source.len() > 2 * 1024 * 1024 {
        return Err(PluginError::invalid("插件檔案超過 2 MiB"));
    }
    let e = Engine::new(Default::default(), Default::default(), Default::default())?;
    e.inspect(source)
}
struct Call {
    id: String,
    method: String,
    params: Transfer,
    deadline: Instant,
    user_auth: bool,
    web_wait: Option<Instant>,
    cancel: CancellationToken,
    reply: oneshot::Sender<Result<Transfer>>,
    _permit: OwnedSemaphorePermit,
}
enum HostReply {
    Operation(Result<Transfer>),
    Login(Arc<LoginRequest>, Result<LoginCompletion>),
}
enum Command {
    Call(Call),
}
#[derive(Clone)]
pub struct Worker {
    sender: mpsc::Sender<Command>,
    tokens: Tokens,
    shutdown: Arc<AtomicBool>,
    slots: Arc<Semaphore>,
    fault: Arc<Mutex<Option<PluginError>>>,
    pub methods: Vec<String>,
    pub media: crate::capabilities::MediaCapabilities,
}
impl Worker {
    pub async fn spawn(
        source: String,
        meta: Meta,
        settings: Value,
        endpoint: Value,
        store: Arc<Store>,
        network: Arc<Network>,
        logs: Logs,
        media: crate::capabilities::MediaCapabilities,
        web_login: Option<Arc<dyn WebLoginProvider>>,
        app_version: String,
    ) -> Result<Self> {
        let (sender, mut receiver) = mpsc::channel::<Command>(40);
        let (ready_tx, ready_rx) = oneshot::channel();
        let tokens: Tokens = Default::default();
        let shutdown = Arc::new(AtomicBool::new(false));
        struct StopInitialization(Option<Arc<AtomicBool>>);
        impl Drop for StopInitialization {
            fn drop(&mut self) {
                if let Some(stop) = &self.0 {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
        let mut initialization = StopInitialization(Some(shutdown.clone()));
        let token_map = tokens.clone();
        let stop = shutdown.clone();
        let fault = Arc::new(Mutex::new(None));
        let thread_fault = fault.clone();
        let thread_name = format!("hpp:{}", meta.id);
        let thread_media = media.clone();
        let guo_io = meta.guo_hosts.as_ref().map(|_| guo::GuoIo {
            runtime: tokio::runtime::Handle::current(),
            store: store.clone(),
            network: network.clone(),
        });
        let run_worker = move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(PluginError::internal(e.to_string())));
                    return;
                }
            };
            let run = async move {
                let make = || {
                    let e = Engine::with_guo(logs.clone(), token_map.clone(), stop.clone(), guo_io.clone())?;
                    if e.inspect(&source)? != meta {
                        return Err(PluginError::invalid("插件身份或設定與安裝時不一致"));
                    }
                    let methods = e.install(
                        &meta,
                        &settings,
                        &endpoint,
                        &thread_media,
                        web_login.is_some(),
                        &app_version,
                    )?;
                    Ok::<_, PluginError>((e, methods))
                };
                let (mut engine, methods) = match make() {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(methods));
                let mut calls: HashMap<String, Call> = HashMap::new();
                let mut queue: VecDeque<Call> = VecDeque::new();
                let mut tasks: HashMap<String, (String, CancellationToken)> = HashMap::new();
                let (done_tx, mut done_rx) =
                    mpsc::channel::<(u64, String, HostReply)>(MAX_HOST_OPERATIONS_PER_PLUGIN);
                let mut generation = 0u64;
                let mut failures = 0;
                let mut idle = Instant::now();
                let mut ticker = tokio::time::interval(Duration::from_millis(2));
                loop {
                    tokio::select! {
                        command=receiver.recv()=>match command{Some(Command::Call(c))=>{queue.push_back(c);idle=Instant::now();},None=>break},
                        Some((epoch,id,result))=done_rx.recv()=>{
                            if epoch == generation {
                                engine.host_operations.borrow_mut().release(&id);
                                if let Some((owner, token)) = tasks.remove(&id) {
                                    if let Some(call) = calls.get_mut(&owner) {
                                        if !token.is_cancelled() && !stop.load(Ordering::Relaxed) {
                                            let result = match result {
                                                HostReply::Operation(result) => result,
                                                HostReply::Login(request, result) => {
                                                    if let Some(started) = call.web_wait.take() {
                                                        call.deadline += started.elapsed();
                                                        engine.set_call_deadline(
                                                            &owner,
                                                            Some(call.deadline),
                                                        );
                                                        let unix = now() + call.deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                                                        let _ = engine.invoke("setDeadline", (owner, unix));
                                                    }
                                                    result.and_then(|result| request.commit(result, &network))
                                                        .map(|url| Transfer::from_json(json!({"finalUrl":url})))
                                                }
                                            };
                                            let _ = engine.invoke("deliver", (id, response(result)));
                                        }
                                    }
                                }
                            }
                        },
                        _=ticker.tick()=>{}
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let expired = calls
                        .iter()
                        .filter(|(_, c)| {
                            c.cancel.is_cancelled()
                                || c.web_wait.is_none() && Instant::now() >= c.deadline
                        })
                        .map(|(id, _)| id.clone())
                        .collect::<Vec<_>>();
                    for id in expired {
                        if let Some(c) = calls.remove(&id) {
                            engine.set_call_deadline(&id, None);
                            let e = if c.cancel.is_cancelled() {
                                PluginError::cancelled()
                            } else {
                                PluginError::timeout()
                            };
                            c.cancel.cancel();
                            let _ = engine.invoke("cancel", (id.clone(),));
                            engine.native.borrow_mut().clear(&id);
                            token_map.lock().unwrap().remove(&id);
                            let _ = c.reply.send(Err(e));
                        }
                    }
                    while calls.len() < 8 {
                        let Some(c) = queue.pop_front() else {
                            break;
                        };
                        if c.cancel.is_cancelled() || Instant::now() >= c.deadline {
                            token_map.lock().unwrap().remove(&c.id);
                            let e = if c.cancel.is_cancelled() {
                                PluginError::cancelled()
                            } else {
                                PluginError::timeout()
                            };
                            let _ = c.reply.send(Err(e));
                            continue;
                        }
                        let id = c.id.clone();
                        engine.call_deadlines.borrow_mut().insert(id.clone(), CallDeadline {
                            end: c.deadline,
                            playback: c.method == "media.resolvePlayback",
                        });
                        let result = engine.invoke(
                            "start",
                            (
                                id.clone(),
                                c.method.clone(),
                                serde_json::to_string(&c.params).unwrap(),
                                now()
                                    + c.deadline
                                        .saturating_duration_since(Instant::now())
                                        .as_millis() as u64,
                            ),
                        );
                        if let Err(e) = result {
                            engine.set_call_deadline(&id, None);
                            token_map.lock().unwrap().remove(&id);
                            let _ = c.reply.send(Err(e));
                        } else {
                            calls.insert(id, c);
                        }
                    }
                    let pump = if calls.is_empty() && engine.runtime.is_job_pending() {
                        engine.initialized.set(false);
                        Err(PluginError::internal("插件調用結束後仍有背景工作"))
                    } else {
                        engine.pump()
                    };
                    if pump.is_err() || engine.interrupted.load(Ordering::Relaxed) {
                        let owner = engine.owner.borrow().clone();
                        let reason = pump.err().unwrap_or_else(PluginError::timeout);
                        failures += 1;
                        if failures >= 3 {
                            let error = PluginError::internal(
                                "運行時連續故障，已停止；請重試或重新啓用插件",
                            );
                            logs.lock().unwrap().push(
                                "error",
                                &error.message,
                                "",
                                error.details.as_ref(),
                            );
                            *thread_fault.lock().unwrap() = Some(error);
                        }
                        for (id, c) in calls.drain() {
                            let e = if id == owner {
                                if c.cancel.is_cancelled() {
                                    PluginError::cancelled()
                                } else {
                                    reason.clone()
                                }
                            } else {
                                PluginError::internal("插件運行時已重建")
                            };
                            c.cancel.cancel();
                            token_map.lock().unwrap().remove(&id);
                            let _ = c.reply.send(Err(e));
                        }
                        for (_, (_, t)) in tasks.drain() {
                            t.cancel();
                        }
                        engine.host_operations.borrow_mut().clear();
                        generation += 1;
                        if failures >= 3 {
                            break;
                        }
                        drop(engine);
                        engine = match make() {
                            Ok((e, _)) => e,
                            Err(e) => {
                                *thread_fault.lock().unwrap() = Some(e);
                                break;
                            }
                        };
                        continue;
                    }
                    let finished = std::mem::take(&mut *engine.finished.borrow_mut());
                    for (id, result) in finished {
                        if let Some(c) = calls.remove(&id) {
                            engine.set_call_deadline(&id, None);
                            c.cancel.cancel();
                            engine.native.borrow_mut().clear(&id);
                            token_map.lock().unwrap().remove(&id);
                            if result.is_ok() {
                                failures = 0;
                            } else if let Err(e) = &result {
                                logs.lock().unwrap().push(
                                    "error",
                                    &e.message,
                                    &id,
                                    e.details.as_ref(),
                                );
                            }
                            let _ = c.reply.send(result);
                        }
                    }
                    let messages = std::mem::take(&mut *engine.outgoing.borrow_mut());
                    for msg in messages {
                        let (id, scope, op, params) = match msg {
                            HostMessage::Request {
                                id,
                                scope,
                                op,
                                params,
                            } => (id, scope, op, params),
                            HostMessage::Abort { id } => {
                                if let Some((_, token)) = tasks.get(&id) {
                                    token.cancel();
                                }
                                continue;
                            }
                        };
                        if op == "webview.open" {
                            let open = (|| {
                                let provider = web_login
                                    .clone()
                                    .filter(|_| {
                                        calls.get(&scope).is_some_and(|c| {
                                            c.user_auth && !c.cancel.is_cancelled()
                                        })
                                    })
                                    .ok_or_else(|| {
                                        PluginError::new("UNSUPPORTED", "請從帳戶登入按鈕打開網頁")
                                    })?;
                                if calls.values().any(|c| c.web_wait.is_some()) {
                                    return Err(PluginError::new(
                                        "RATE_LIMITED",
                                        "該插件已有登入窗口",
                                    ));
                                }
                                Ok((
                                    provider,
                                    Arc::new(LoginRequest::parse(params.json(), &network)?),
                                ))
                            })();
                            match open {
                                Err(error) => {
                                    engine.host_operations.borrow_mut().release(&id);
                                    let _ = engine.invoke("deliver", (id, response(Err(error))));
                                }
                                Ok((provider, request)) => {
                                    let call = calls.get_mut(&scope).unwrap();
                                    call.web_wait = Some(Instant::now());
                                    engine.set_call_deadline(&scope, None);
                                    let _ = engine
                                        .invoke("setDeadline", (scope.clone(), rquickjs::Null));
                                    let cancel = call.cancel.child_token();
                                    tasks.insert(id.clone(), (scope, cancel.clone()));
                                    let (done, epoch, plugin) =
                                        (done_tx.clone(), generation, meta.id.clone());
                                    tokio::spawn(async move {
                                        let close = cancel.child_token();
                                        let future =
                                            provider.open(plugin, request.clone(), close.clone());
                                        let result = tokio::select! {biased;
                                            _ = cancel.cancelled() => Err(PluginError::cancelled()),
                                            v = tokio::time::timeout(Duration::from_secs(request.timeout_sec), future) => v.unwrap_or_else(|_| Err(PluginError::timeout()))
                                        };
                                        close.cancel();
                                        let _ = done
                                            .send((
                                                epoch,
                                                id,
                                                HostReply::Login(request, result),
                                            ))
                                            .await;
                                    });
                                }
                            }
                            continue;
                        }
                        let Some(c) = calls.get(&scope) else {
                            engine.host_operations.borrow_mut().release(&id);
                            continue;
                        };
                        let cancel = c.cancel.child_token();
                        tasks.insert(id.clone(), (scope, cancel.clone()));
                        let store = store.clone();
                        let network = network.clone();
                        let done = done_tx.clone();
                        let epoch = generation;
                        // Keep all HTTP futures and pooled connections of a synchronous
                        // module off the JS thread, including ordinary async HPP calls.
                        let runtime = guo_io.as_ref().map(|io| io.runtime.clone())
                            .unwrap_or_else(tokio::runtime::Handle::current);
                        runtime.spawn(async move {
                            let result = async {
                                if op == "http" {
                                    network.fetch(params, cancel.clone()).await
                                } else if let Some(op) = op.strip_prefix("storage.") {
                                    store.operation(op, &params)
                                } else if let Some(op) = op.strip_prefix("cookies.") {
                                    network.cookies(op, params.json()).map(Transfer::from_json)
                                } else if op == "sleep" {
                                    tokio::time::sleep(Duration::from_millis(
                                        params.json()["ms"].as_u64().unwrap_or(0).min(60000),
                                    ))
                                    .await;
                                    Ok(Transfer::Null)
                                } else {
                                    Err(PluginError::new("UNSUPPORTED", "宿主方法未實現"))
                                }
                            };
                            let result = tokio::select! {biased; _=cancel.cancelled()=>Err(PluginError::cancelled()),r=result=>r};
                            let _ = done
                                .send((epoch, id, HostReply::Operation(result)))
                                .await;
                        });
                    }
                    tasks.retain(|_, (_, t)| !t.is_cancelled());
                    if calls.is_empty()
                        && queue.is_empty()
                        && idle.elapsed() > Duration::from_secs(300)
                    {
                        break;
                    }
                }
                for (_, c) in calls.drain() {
                    c.cancel.cancel();
                    let _ = c.reply.send(Err(PluginError::cancelled()));
                }
                for c in queue {
                    c.cancel.cancel();
                    let _ = c.reply.send(Err(PluginError::cancelled()));
                }
                for token in token_map.lock().unwrap().values() {
                    token.cancel();
                }
            };
            rt.block_on(run);
        };
        std::thread::Builder::new()
            .name(thread_name)
            .spawn(run_worker)
            .map_err(|e| PluginError::internal(format!("無法創建插件線程：{e}")))?;
        let methods = ready_rx
            .await
            .map_err(|_| PluginError::internal("插件初始化線程退出"))??;
        initialization.0.take();
        Ok(Self {
            sender,
            tokens,
            shutdown,
            slots: Arc::new(Semaphore::new(40)),
            methods,
            media,
            fault,
        })
    }
    pub fn closed(&self) -> bool {
        self.sender.is_closed()
    }
    pub fn fault(&self) -> Option<PluginError> {
        self.fault.lock().unwrap().clone()
    }
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        for t in self.tokens.lock().unwrap().values() {
            t.cancel();
        }
    }
    pub async fn stop_and_wait(&self) -> Result<()> {
        self.stop();
        tokio::time::timeout(Duration::from_secs(3), self.sender.closed())
            .await
            .map_err(|_| PluginError::internal("舊插件尚未停止，請重試更新"))
    }
    pub fn cancel(&self, id: &str) {
        if let Some(t) = self.tokens.lock().unwrap().get(id) {
            t.cancel();
        }
    }
    pub async fn call(
        &self,
        id: String,
        method: String,
        params: Transfer,
        budget: Duration,
    ) -> Result<Transfer> {
        self.call_scoped(id, method, params, budget, false).await
    }
    pub async fn call_scoped(
        &self,
        id: String,
        method: String,
        params: Transfer,
        budget: Duration,
        user_auth: bool,
    ) -> Result<Transfer> {
        params.validate(8 * 1024 * 1024)?;
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| PluginError::new("RATE_LIMITED", "插件調用隊列已滿"))?;
        let cancel = CancellationToken::new();
        // Dropping an IPC/refresh future must also cancel work owned by that call.
        struct CancelOnDrop(CancellationToken);
        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let _cancel_on_drop = CancelOnDrop(cancel.clone());
        {
            let mut tokens = self.tokens.lock().unwrap();
            if tokens.contains_key(&id) {
                return Err(PluginError::invalid("requestId 重複"));
            }
            tokens.insert(id.clone(), cancel.clone());
        }
        let (reply, receive) = oneshot::channel();
        if self
            .sender
            .try_send(Command::Call(Call {
                id: id.clone(),
                method,
                params,
                deadline: Instant::now() + budget,
                user_auth,
                web_wait: None,
                cancel,
                reply,
                _permit: permit,
            }))
            .is_err()
        {
            self.tokens.lock().unwrap().remove(&id);
            return Err(PluginError::new("RATE_LIMITED", "插件調用不可用"));
        }
        receive
            .await
            .map_err(|_| PluginError::internal("插件運行時已停止"))?
    }
}
