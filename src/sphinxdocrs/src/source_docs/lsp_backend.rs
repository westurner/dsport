//! Optional trusted-local LSP process adapter.
//!
//! This module is deliberately feature-gated. It is not a sandbox: callers
//! should use it only for trusted local language-server commands. Protected
//! modes remain unavailable until an audited OS sandbox provider exists.

use std::collections::HashSet;
#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::config::{
    MxcLspConfig, SourceDocsSettings, SourceSandboxEngine, SourceSandboxMode,
    sandboxing_disabled_by_env,
};
#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
use super::config::{MxcLspContainment, MxcNetworkAction};
use super::model::{
    AnalysisDiagnostic, AnalysisError, AnalysisSnapshot, DeclarationKind, DiagnosticSeverity,
    SourceAnalysisRequest, SourceBackendKind, SourceDeclaration, SourceLanguage, SourcePosition,
    SourceSpan, Visibility, normalize_path, normalize_text,
};
use super::provider::SourceSnapshotProvider;

type AnalyzeFileResult = (
    Vec<SourceDeclaration>,
    Vec<AnalysisDiagnostic>,
    bool,
    usize,
    bool,
    usize,
    bool,
);

const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCE_DOCUMENT_BYTES: usize = 1024 * 1024;
const MAX_REQUEST_TIMEOUT_MS: u64 = 5 * 60 * 1000;
const MAX_SESSION_DURATION: Duration = Duration::from_secs(30 * 60);
const MAX_SOURCE_FILES: usize = 2_048;
const MAX_DIAGNOSTICS: usize = 50_000;
const MAX_DIRECTORY_ENTRIES: usize = 100_000;
const MAX_HOVER_REQUESTS: usize = 256;
const MAX_DEFINITION_REQUESTS: usize = 256;
const MAX_HOVER_CONTENT_BYTES: usize = 64 * 1024;
const MAX_SERVER_INFO_FIELD_BYTES: usize = 256;
const CLIENT_NAME: &str = "sphinxdocrs";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const CLIENT_CAPABILITY_PROFILE: &str = "document-symbol-hover-definition-v1";

/// Raw nested LSP `textDocument/documentSymbol` tree for a single source file.
#[derive(Debug, Clone)]
pub struct LspFileSymbolTree {
    pub path: PathBuf,
    pub server_identity: Option<String>,
    pub symbols: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct LspServerConfig {
    pub command: Vec<String>,
    pub workspace_root: PathBuf,
    pub language: SourceLanguage,
    pub request_timeout: Duration,
    pub allow_fallback: bool,
    pub environment: Vec<(String, String)>,
    pub server_environment: Vec<(String, String)>,
    pub max_message_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
enum LspExecutionMode {
    TrustedLocal,
    ProtectedLsp {
        engine: SourceSandboxEngine,
        read_only_roots: Vec<PathBuf>,
        environment: Vec<(String, String)>,
        mxc_config: MxcLspConfig,
    },
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
trait SandboxProvider {
    fn spawn_lsp(
        &self,
        config: &LspServerConfig,
        executable: &Path,
        read_only_roots: &[PathBuf],
        environment: &[(String, String)],
        mxc_config: &MxcLspConfig,
    ) -> Result<LspChild, AnalysisError>;
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
struct MxcSandboxProvider;

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
impl SandboxProvider for MxcSandboxProvider {
    fn spawn_lsp(
        &self,
        config: &LspServerConfig,
        executable: &Path,
        read_only_roots: &[PathBuf],
        environment: &[(String, String)],
        mxc_config: &MxcLspConfig,
    ) -> Result<LspChild, AnalysisError> {
        let request =
            Self::prepare_lsp(config, executable, read_only_roots, environment, mxc_config)?;
        let process = mxc_sdk::v1::spawn_with_procfs_policy(
            request,
            mxc_procfs_policy(mxc_config),
            Default::default(),
        )
        .map_err(|error| unavailable("mxc-sandbox", &error.to_string()))?;
        Ok(LspChild::Mxc(process))
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
impl MxcSandboxProvider {
    fn prepare_lsp(
        config: &LspServerConfig,
        executable: &Path,
        read_only_roots: &[PathBuf],
        environment: &[(String, String)],
        mxc_config: &MxcLspConfig,
    ) -> Result<mxc_sdk::v1::ContainerRequest, AnalysisError> {
        use mxc_sdk::v1::UiPolicy;
        use mxc_sdk::v1::policy::{
            FilesystemPolicy, NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy,
        };

        let workspace_root =
            config
                .workspace_root
                .canonicalize()
                .map_err(|error| AnalysisError::Io {
                    path: config.workspace_root.display().to_string(),
                    message: error.to_string(),
                })?;
        let mut readonly_paths = vec![workspace_root.clone()];
        readonly_paths.extend(read_only_roots.iter().cloned());
        readonly_paths = canonicalize_mxc_paths(&readonly_paths, "read-only")?;
        let readwrite_paths = canonicalize_mxc_paths(&mxc_config.readwrite_paths, "read-write")?;
        let denied_paths = canonicalize_mxc_paths(&mxc_config.denied_paths, "denied")?;
        let mut child_environment = environment.iter().cloned().collect::<BTreeMap<_, _>>();
        child_environment.extend(config.server_environment.iter().cloned());
        let argv = std::iter::once(executable.to_string_lossy().into_owned())
            .chain(config.command.iter().skip(1).cloned())
            .collect::<Vec<_>>();
        let containment = mxc_containment(mxc_config.containment)?;
        let backend = mxc_backend_for_containment(mxc_config.containment)?;
        let command = mxc_sdk::mxc_common::cmdline::cmdline_from_argv_for_context(
            &argv,
            mxc_sdk::mxc_common::cmdline::CommandLineContext::for_backend(&backend),
        )
        .map_err(|error| unavailable("mxc-command", &error.to_string()))?;
        Ok(mxc_sdk::v1::ContainerRequest {
            command,
            containment,
            filesystem: Some(FilesystemPolicy {
                readwrite_paths: readwrite_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
                readonly_paths: readonly_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
                denied_paths: denied_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
                clear_policy_on_exit: Some(true),
            }),
            network: Some(NetworkPolicy {
                egress: Some(NetworkEgressPolicy {
                    default: Some(mxc_network_action(mxc_config.egress)),
                    ..Default::default()
                }),
                ingress: Some(NetworkIngressPolicy {
                    default: Some(mxc_network_action(mxc_config.ingress)),
                    host_loopback: Some(mxc_network_action(mxc_config.host_loopback)),
                }),
                runtime_config: None,
            }),
            ui: Some(UiPolicy::default()),
            timeout_ms: Some(mxc_config.timeout_ms),
            working_directory: Some(workspace_root.to_string_lossy().into_owned()),
            environment: Some(child_environment.into_iter().collect()),
            inherit_default_environment: Some(false),
            ..mxc_sdk::v1::ContainerRequest::new(String::new())
        })
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
struct AiSandboxProvider;

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
impl SandboxProvider for AiSandboxProvider {
    fn spawn_lsp(
        &self,
        config: &LspServerConfig,
        executable: &Path,
        read_only_roots: &[PathBuf],
        environment: &[(String, String)],
        mxc_config: &MxcLspConfig,
    ) -> Result<LspChild, AnalysisError> {
        let request =
            Self::prepare_lsp(config, executable, read_only_roots, environment, mxc_config)?;
        let child = request
            .spawn_with_stdio_in_process_group()
            .map_err(|error| unavailable("ai-sandbox", &error.to_string()))?;
        Ok(LspChild::Direct(child))
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
impl AiSandboxProvider {
    fn prepare_lsp(
        config: &LspServerConfig,
        executable: &Path,
        read_only_roots: &[PathBuf],
        environment: &[(String, String)],
        mxc_config: &MxcLspConfig,
    ) -> Result<ai_sandbox::SandboxExecRequest, AnalysisError> {
        let workspace_root =
            config
                .workspace_root
                .canonicalize()
                .map_err(|error| AnalysisError::Io {
                    path: config.workspace_root.display().to_string(),
                    message: error.to_string(),
                })?;
        let mut roots = vec![workspace_root.clone()];
        roots.extend(read_only_roots.iter().cloned());
        let roots = canonicalize_mxc_paths(&roots, "read-only")?;
        let mut child_environment = environment.iter().cloned().collect::<BTreeMap<_, _>>();
        child_environment.extend(config.server_environment.iter().cloned());
        let command = ai_sandbox::SandboxCommand {
            program: executable.as_os_str().to_os_string(),
            args: config.command.iter().skip(1).cloned().collect(),
            cwd: workspace_root,
            env: child_environment.into_iter().collect::<HashMap<_, _>>(),
        };
        let policy_json = mxc_policy_json(mxc_config, &roots);
        ai_sandbox::SandboxManager::new()
            .create_exec_request_from_mxc_json(command, &policy_json)
            .map_err(|error| unavailable("ai-sandbox-mxc-config", &error.to_string()))
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn mxc_policy_json(config: &MxcLspConfig, readonly_paths: &[PathBuf]) -> String {
    let containment = match config.containment {
        MxcLspContainment::Process => "process",
        MxcLspContainment::Bubblewrap => "bubblewrap",
        MxcLspContainment::Seatbelt => "seatbelt",
    };
    let action = |action| match action {
        MxcNetworkAction::Deny => "deny",
        MxcNetworkAction::Allow => "allow",
    };
    serde_json::json!({
        "containment": containment,
        "filesystem": {
            "mount_procfs": config.mount_procfs,
            "readonly_paths": readonly_paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            "readwrite_paths": config.readwrite_paths,
            "denied_paths": config.denied_paths,
        },
        "network": {
            "egress": { "default": action(config.egress) },
            "ingress": {
                "default": action(config.ingress),
                "host_loopback": action(config.host_loopback),
            },
        },
        "timeout_ms": config.timeout_ms,
    })
    .to_string()
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn mxc_procfs_policy(mxc_config: &MxcLspConfig) -> mxc_sdk::v1::ProcfsPolicy {
    if mxc_config.mount_procfs {
        mxc_sdk::v1::ProcfsPolicy::Mount
    } else {
        mxc_sdk::v1::ProcfsPolicy::Omit
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn mxc_network_action(action: MxcNetworkAction) -> mxc_sdk::v1::NetworkAction {
    match action {
        MxcNetworkAction::Deny => mxc_sdk::v1::NetworkAction::Deny,
        MxcNetworkAction::Allow => mxc_sdk::v1::NetworkAction::Allow,
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn mxc_containment(
    containment: MxcLspContainment,
) -> Result<mxc_sdk::v1::Containment, AnalysisError> {
    match containment {
        MxcLspContainment::Process => Ok(mxc_sdk::v1::Containment::Process),
        MxcLspContainment::Bubblewrap if cfg!(target_os = "linux") => {
            Ok(mxc_sdk::v1::Containment::Bubblewrap)
        }
        MxcLspContainment::Seatbelt if cfg!(target_os = "macos") => {
            Ok(mxc_sdk::v1::Containment::Seatbelt(Default::default()))
        }
        MxcLspContainment::Bubblewrap => Err(unavailable(
            "mxc-sandbox",
            "MXC Bubblewrap containment is only available on Linux",
        )),
        MxcLspContainment::Seatbelt => Err(unavailable(
            "mxc-sandbox",
            "MXC Seatbelt containment is only available on macOS",
        )),
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn mxc_backend_for_containment(
    containment: MxcLspContainment,
) -> Result<mxc_sdk::mxc_common::models::ContainmentBackend, AnalysisError> {
    use mxc_sdk::mxc_common::models::ContainmentBackend;

    match containment {
        MxcLspContainment::Process if cfg!(target_os = "linux") => {
            Ok(ContainmentBackend::Bubblewrap)
        }
        MxcLspContainment::Process if cfg!(target_os = "macos") => Ok(ContainmentBackend::Seatbelt),
        MxcLspContainment::Bubblewrap if cfg!(target_os = "linux") => {
            Ok(ContainmentBackend::Bubblewrap)
        }
        MxcLspContainment::Seatbelt if cfg!(target_os = "macos") => {
            Ok(ContainmentBackend::Seatbelt)
        }
        _ => Err(unavailable(
            "mxc-sandbox",
            "configured MXC containment does not match this platform",
        )),
    }
}

#[cfg(all(
    feature = "source-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn canonicalize_mxc_paths(paths: &[PathBuf], access: &str) -> Result<Vec<PathBuf>, AnalysisError> {
    paths
        .iter()
        .map(|path| {
            path.canonicalize().map_err(|error| AnalysisError::Io {
                path: format!("MXC {access} path {}", path.display()),
                message: error.to_string(),
            })
        })
        .collect()
}

trait SourceLspClient {
    fn request(&mut self, method: &str, params: Value) -> Result<Value, AnalysisError>;
    fn notify(&self, method: &str, params: Value) -> Result<(), AnalysisError>;
    fn wait_for_document_ready(&mut self, _uri: &str) -> Result<(), AnalysisError> {
        Ok(())
    }
    fn take_diagnostics(
        &self,
        workspace_root: &Path,
        limit: usize,
        output: &mut Vec<AnalysisDiagnostic>,
    );
    fn supports_hover(&self) -> bool;
    fn supports_definition(&self) -> bool;
    fn shutdown(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocumentReadinessProtocol {
    /// Server handles `documentSymbol` immediately after `didOpen` without
    /// requiring a separate elaboration-completion notification.
    Immediate,
    /// Server emits per-document progress notifications (for example Lean 4's
    /// `$/lean/fileProgress`) where a non-empty payload indicates ongoing work
    /// and an empty payload signals completion.
    NotificationProgress {
        method: &'static str,
        initial_probe: Duration,
    },
}

impl DocumentReadinessProtocol {
    fn from_initialize(language: SourceLanguage, initialized: &Value) -> Self {
        let server_name = initialized
            .get("serverInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if language == SourceLanguage::Lean && server_name.to_ascii_lowercase().contains("lean") {
            return Self::NotificationProgress {
                method: "$/lean/fileProgress",
                initial_probe: Duration::from_millis(150),
            };
        }
        Self::Immediate
    }

    fn notification_processing_state(self, message: &RpcMessage, uri: &str) -> Option<bool> {
        let Self::NotificationProgress { method, .. } = self else {
            return None;
        };
        if message.method.as_deref() != Some(method) {
            return None;
        }
        let params = message.params.as_ref()?;
        match method {
            "$/lean/fileProgress" => {
                let msg_uri = params
                    .get("textDocument")
                    .and_then(|doc| doc.get("uri"))
                    .and_then(Value::as_str)?;
                if msg_uri != uri {
                    return None;
                }
                let active = params
                    .get("processing")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| !arr.is_empty());
                Some(active)
            }
            _ => None,
        }
    }
}

impl LspServerConfig {
    pub fn from_settings(
        settings: &SourceDocsSettings,
        language: SourceLanguage,
        source_root: &Path,
    ) -> Result<Self, AnalysisError> {
        let key = language.to_string();
        let command = settings
            .lsp_servers
            .get(&key)
            .cloned()
            .ok_or_else(|| unavailable(&key, "no server argv configured"))?;
        let server_environment = settings
            .lsp_server_environment_for(&key)
            .map_err(AnalysisError::InvalidRequest)?;
        let read_only_roots = settings
            .lsp_read_only_roots_for(&key)
            .map_err(AnalysisError::InvalidRequest)?;
        let workspace_root = settings
            .lsp_workspace_root
            .clone()
            .unwrap_or_else(|| source_root.to_path_buf());
        if !workspace_root.is_absolute() {
            return Err(AnalysisError::InvalidRequest(
                "LSP workspace root must be absolute".to_string(),
            ));
        }
        if command.iter().any(|part| part.contains('\0')) {
            return Err(AnalysisError::InvalidRequest(
                "LSP command arguments cannot contain NUL".to_string(),
            ));
        }
        if settings.lsp_timeout_ms == 0 || settings.lsp_timeout_ms > MAX_REQUEST_TIMEOUT_MS {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP timeout must be between 1 and {MAX_REQUEST_TIMEOUT_MS} milliseconds"
            )));
        }
        if settings.effective_lsp_sandbox_mode() == SourceSandboxMode::ProtectedLsp
            && read_only_roots.is_empty()
        {
            return Err(unavailable(
                &language.to_string(),
                "protected-lsp requires explicit read-only toolchain roots",
            ));
        }
        Ok(Self {
            command,
            workspace_root,
            language,
            request_timeout: Duration::from_millis(settings.lsp_timeout_ms),
            allow_fallback: settings.lsp_allow_fallback,
            environment: Vec::new(),
            server_environment,
            max_message_bytes: MAX_MESSAGE_BYTES,
        })
    }
}

#[derive(Debug)]
enum WorkerRequest {
    Rpc {
        id: u64,
        method: String,
        params: Value,
        response: Sender<Result<Value, String>>,
    },
    Notify {
        method: String,
        params: Value,
    },
    Shutdown,
}

#[derive(Debug)]
struct RpcMessage {
    id: Option<u64>,
    method: Option<String>,
    result: Option<Value>,
    error: Option<Value>,
    params: Option<Value>,
}

#[cfg(windows)]
struct WindowsJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl WindowsJob {
    fn assign(child: &Child) -> std::io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null;
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };

        unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = 64;
            let configured = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const _,
                std::mem::size_of_val(&limits) as u32,
            );
            if configured == 0 {
                let error = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(error);
            }
            let process: HANDLE = child.as_raw_handle() as HANDLE;
            if AssignProcessToJobObject(handle, process) == 0 {
                let error = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(error);
            }
            Ok(Self { handle })
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

enum LspChild {
    Direct(Child),
    #[cfg(all(
        feature = "source-sandbox",
        any(target_os = "linux", target_os = "macos")
    ))]
    Mxc(mxc_sdk::v1::MxcProcess),
}

impl LspChild {
    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        match self {
            Self::Direct(child) => child.stdin.take().map(|stream| Box::new(stream) as _),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.take_stdin(),
        }
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        match self {
            Self::Direct(child) => child.stdout.take().map(|stream| Box::new(stream) as _),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.take_stdout(),
        }
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        match self {
            Self::Direct(child) => child.stderr.take().map(|stream| Box::new(stream) as _),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.take_stderr(),
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<i32>> {
        match self {
            Self::Direct(child) => child
                .try_wait()
                .map(|status| status.map(|status| status.code().unwrap_or(-1))),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.try_wait(),
        }
    }

    fn kill(&mut self) -> std::io::Result<()> {
        match self {
            Self::Direct(child) => child.kill(),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.kill(),
        }
    }

    fn wait(&mut self) -> std::io::Result<()> {
        match self {
            Self::Direct(child) => child.wait().map(|_| ()),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(process) => process.wait().map(|_| ()),
        }
    }

    fn direct_child(&self) -> Option<&Child> {
        match self {
            Self::Direct(child) => Some(child),
            #[cfg(all(
                feature = "source-sandbox",
                any(target_os = "linux", target_os = "macos")
            ))]
            Self::Mxc(_) => None,
        }
    }
}

struct LspProcess {
    child: LspChild,
    requests: Sender<WorkerRequest>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    notifications: Receiver<RpcMessage>,
    buffered_notifications: Mutex<Vec<RpcMessage>>,
    stderr: Option<JoinHandle<String>>,
    stderr_tail: String,
    next_id: u64,
    config: LspServerConfig,
    terminated: bool,
    session_deadline: Instant,
    server_identity: String,
    server_capability_identity: String,
    readiness_protocol: DocumentReadinessProtocol,
    hover_supported: bool,
    definition_supported: bool,
    #[cfg(windows)]
    job: Option<WindowsJob>,
}

#[cfg(test)]
static LSP_TEST_START_LOCK: Mutex<()> = Mutex::new(());

impl LspProcess {
    fn start(
        mut config: LspServerConfig,
        execution: LspExecutionMode,
    ) -> Result<Self, AnalysisError> {
        #[cfg(test)]
        let _startup_guard = LSP_TEST_START_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if !cfg!(any(unix, windows)) {
            return Err(unavailable(
                "platform",
                "LSP process-tree cleanup is unsupported on this platform",
            ));
        }
        if config.request_timeout.is_zero()
            || config.request_timeout > Duration::from_millis(MAX_REQUEST_TIMEOUT_MS)
        {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP timeout must not exceed {MAX_REQUEST_TIMEOUT_MS} milliseconds"
            )));
        }
        config.workspace_root =
            config
                .workspace_root
                .canonicalize()
                .map_err(|error| AnalysisError::Io {
                    path: config.workspace_root.display().to_string(),
                    message: error.to_string(),
                })?;
        for (key, value) in &config.server_environment {
            super::config::validate_lsp_environment_entry(
                key,
                value,
                "source_lsp_server_environment",
            )
            .map_err(AnalysisError::InvalidRequest)?;
        }
        let executable = config.command.first().ok_or_else(|| {
            AnalysisError::InvalidRequest("LSP command argv is empty".to_string())
        })?;
        let executable = resolve_executable(executable, &config.workspace_root)?;
        let session_timeout = match &execution {
            LspExecutionMode::TrustedLocal => MAX_SESSION_DURATION,
            LspExecutionMode::ProtectedLsp { mxc_config, .. } => {
                Duration::from_millis(u64::from(mxc_config.timeout_ms)).min(MAX_SESSION_DURATION)
            }
        };
        let mut child = match execution {
            LspExecutionMode::TrustedLocal => {
                let mut command = Command::new(&executable);
                command
                    .args(&config.command[1..])
                    .current_dir(&config.workspace_root)
                    .env_clear()
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                for (key, value) in &config.environment {
                    if key.starts_with("LC_") || key == "LANG" {
                        command.env(key, value);
                    }
                }
                for (key, value) in &config.server_environment {
                    command.env(key, value);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    command.process_group(0);
                }
                LspChild::Direct(command.spawn().map_err(|error| {
                    AnalysisError::BackendUnavailable {
                        backend: "lsp".to_string(),
                        message: format!("failed to start configured server: {error}"),
                    }
                })?)
            }
            LspExecutionMode::ProtectedLsp {
                engine,
                read_only_roots,
                environment,
                mxc_config,
            } => {
                #[cfg(all(
                    feature = "source-sandbox",
                    any(target_os = "linux", target_os = "macos")
                ))]
                {
                    let provider: &dyn SandboxProvider = match engine {
                        SourceSandboxEngine::Mxc => &MxcSandboxProvider,
                        SourceSandboxEngine::AiSandbox => &AiSandboxProvider,
                    };
                    provider.spawn_lsp(
                        &config,
                        &executable,
                        &read_only_roots,
                        &environment,
                        &mxc_config,
                    )?
                }
                #[cfg(not(all(
                    feature = "source-sandbox",
                    any(target_os = "linux", target_os = "macos")
                )))]
                {
                    let _ = (engine, read_only_roots, environment, mxc_config, executable);
                    return Err(unavailable(
                        "sandbox",
                        "protected LSP is unsupported on this platform or feature set",
                    ));
                }
            }
        };
        #[cfg(windows)]
        // Assignment is immediately after spawn; this guarantees cleanup of
        // descendants after assignment, but is not a sandbox boundary.
        let job = match child.direct_child() {
            Some(child) => match WindowsJob::assign(child) {
                Ok(job) => Some(job),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AnalysisError::BackendUnavailable {
                        backend: "lsp-windows-job".into(),
                        message: format!("unable to establish child cleanup job: {error}"),
                    });
                }
            },
            None => None,
        };
        let stderr = child.take_stderr().map(|mut stderr| {
            thread::spawn(move || {
                let mut captured = Vec::with_capacity(8192);
                let mut buffer = [0u8; 4096];
                loop {
                    match stderr.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            let remaining = 8192usize.saturating_sub(captured.len());
                            captured.extend_from_slice(&buffer[..count.min(remaining)]);
                        }
                    }
                }
                String::from_utf8_lossy(&captured).into_owned()
            })
        });
        let writer = child
            .take_stdin()
            .ok_or_else(|| unavailable("lsp", "stdin unavailable"))?;
        let stdout = child
            .take_stdout()
            .ok_or_else(|| unavailable("lsp", "stdout unavailable"))?;
        let (requests, receiver) = mpsc::channel();
        let (responses, response_receiver) = mpsc::channel();
        let (notifications, notification_receiver) = mpsc::sync_channel(256);
        let reader = spawn_reader(stdout, responses, notifications, config.max_message_bytes);
        let writer_thread = spawn_writer(
            writer,
            receiver,
            response_receiver,
            config.max_message_bytes.min(MAX_MESSAGE_BYTES),
        );
        let mut process = Self {
            child,
            requests,
            reader: Some(reader),
            writer: Some(writer_thread),
            notifications: notification_receiver,
            buffered_notifications: Mutex::new(Vec::new()),
            stderr,
            stderr_tail: String::new(),
            next_id: 1,
            config,
            terminated: false,
            session_deadline: Instant::now() + session_timeout,
            server_identity: "unreported".into(),
            server_capability_identity: "unreported".into(),
            readiness_protocol: DocumentReadinessProtocol::Immediate,
            hover_supported: false,
            definition_supported: false,
            #[cfg(windows)]
            job,
        };
        let root_uri = file_uri(&process.config.workspace_root)?;
        let initialized = match process.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "workspaceFolders": [{ "uri": root_uri, "name": "workspace" }],
                "capabilities": {
                    "textDocument": {
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        "hover": { "contentFormat": ["markdown", "plaintext"] },
                        "definition": { "linkSupport": true }
                    }
                },
                "clientInfo": { "name": CLIENT_NAME, "version": CLIENT_VERSION }
            }),
        ) {
            Ok(initialized) => initialized,
            Err(error) => {
                process.terminate();
                let stderr = process.stderr_tail.trim();
                if stderr.is_empty() {
                    return Err(error);
                }
                return Err(AnalysisError::BackendUnavailable {
                    backend: "lsp".into(),
                    message: format!("{error}; server stderr: {stderr}"),
                });
            }
        };
        if !initialized.is_object() {
            process.terminate();
            return Err(protocol_error("initialize returned a non-object result"));
        }
        process.server_identity = initialize_server_identity(&initialized);
        process.server_capability_identity = initialize_capability_identity(&initialized);
        process.readiness_protocol =
            DocumentReadinessProtocol::from_initialize(process.config.language, &initialized);
        let capabilities = initialized.get("capabilities");
        process.hover_supported = capabilities
            .and_then(|capabilities| capabilities.get("hoverProvider"))
            .is_some_and(|capability| !capability.is_null() && capability != false);
        process.definition_supported = capabilities
            .and_then(|capabilities| capabilities.get("definitionProvider"))
            .is_some_and(|capability| !capability.is_null() && capability != false);
        if !capabilities
            .and_then(|capabilities| capabilities.get("documentSymbolProvider"))
            .is_some_and(|capability| !capability.is_null() && capability != false)
        {
            process.terminate();
            return Err(unavailable(
                "server",
                "documentSymbolProvider is not advertised",
            ));
        }
        process.notify("initialized", json!({}))?;
        Ok(process)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, AnalysisError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let (response, receiver) = mpsc::channel();
        self.requests
            .send(WorkerRequest::Rpc {
                id,
                method: method.to_string(),
                params,
                response,
            })
            .map_err(|_| protocol_error("LSP writer stopped"))?;
        let deadline = (Instant::now() + self.config.request_timeout).min(self.session_deadline);
        loop {
            let now = Instant::now();
            if now >= deadline {
                self.terminate();
                return Err(AnalysisError::BackendUnavailable {
                    backend: "lsp".to_string(),
                    message: format!("request {method} timed out"),
                });
            }
            match receiver.recv_timeout((deadline - now).min(Duration::from_millis(25))) {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(error)) => return Err(protocol_error(&error)),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(protocol_error("LSP reader stopped"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.child.try_wait().ok().flatten().is_some() {
                        self.terminate();
                        return Err(AnalysisError::BackendUnavailable {
                            backend: "lsp".into(),
                            message: format!("server exited during {method}"),
                        });
                    }
                }
            }
        }
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), AnalysisError> {
        self.requests
            .send(WorkerRequest::Notify {
                method: method.to_string(),
                params,
            })
            .map_err(|_| protocol_error("LSP writer stopped"))
    }

    fn wait_for_document_ready(&mut self, uri: &str) -> Result<(), AnalysisError> {
        let DocumentReadinessProtocol::NotificationProgress {
            method,
            initial_probe,
        } = self.readiness_protocol
        else {
            return Ok(());
        };
        let deadline = (Instant::now() + self.config.request_timeout).min(self.session_deadline);
        let probe_deadline = (Instant::now() + initial_probe).min(deadline);
        let mut saw_active_processing = false;

        loop {
            let now = Instant::now();
            let current_limit = if saw_active_processing {
                deadline
            } else {
                probe_deadline
            };
            if now >= current_limit {
                if saw_active_processing {
                    self.terminate();
                    return Err(AnalysisError::BackendUnavailable {
                        backend: "lsp".to_string(),
                        message: format!(
                            "LSP document readiness ({method}) timed out for {uri}"
                        ),
                    });
                }
                return Ok(());
            }
            let wait_for = (current_limit - now).min(Duration::from_millis(20));
            let received = if wait_for.is_zero() {
                self.notifications.try_recv().ok()
            } else {
                match self.notifications.recv_timeout(wait_for) {
                    Ok(msg) => Some(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if saw_active_processing && self.child.try_wait().ok().flatten().is_some() {
                            self.terminate();
                            return Err(AnalysisError::BackendUnavailable {
                                backend: "lsp".into(),
                                message: format!("LSP server exited during {method}"),
                            });
                        }
                        None
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                }
            };
            let Some(message) = received else {
                continue;
            };
            match self
                .readiness_protocol
                .notification_processing_state(&message, uri)
            {
                Some(true) => saw_active_processing = true,
                Some(false) => return Ok(()),
                None => {
                    if let Ok(mut buffered) = self.buffered_notifications.lock() {
                        buffered.push(message);
                    }
                }
            }
        }
    }

    fn take_diagnostics(
        &self,
        workspace_root: &Path,
        limit: usize,
        output: &mut Vec<AnalysisDiagnostic>,
    ) {
        let Ok(workspace_root) = workspace_root.canonicalize() else {
            return;
        };
        let mut messages = Vec::new();
        if let Ok(mut buffered) = self.buffered_notifications.lock() {
            messages.append(&mut *buffered);
        }
        while let Ok(message) = self.notifications.try_recv() {
            messages.push(message);
        }
        for message in messages {
            if message.method.as_deref() != Some("textDocument/publishDiagnostics") {
                continue;
            }
            let params = message.params.unwrap_or(Value::Null);
            if let Some(items) = params.get("diagnostics").and_then(Value::as_array) {
                for item in items.iter().take(limit.saturating_sub(output.len())) {
                    let message = item
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("language server diagnostic")
                        .to_string();
                    let diagnostic_path = params
                        .get("uri")
                        .and_then(Value::as_str)
                        .and_then(|uri| diagnostic_path_from_uri(uri, &workspace_root));
                    let source_text = diagnostic_path
                        .as_ref()
                        .and_then(|path| std::fs::read_to_string(path).ok());
                    let source = item.get("range").and_then(|range| {
                        let source_text = source_text.as_deref()?;
                        let (start, end) = positions_from_range(range, source_text)?;
                        Some(SourceSpan::new(diagnostic_path.as_ref()?, start, Some(end)))
                    });
                    output.push(AnalysisDiagnostic {
                        severity: match item.get("severity").and_then(Value::as_u64) {
                            Some(1) => DiagnosticSeverity::Error,
                            Some(3 | 4) => DiagnosticSeverity::Info,
                            _ => DiagnosticSeverity::Warning,
                        },
                        backend: "lsp".into(),
                        message,
                        source,
                        declaration: None,
                    });
                }
            }
        }
    }

    fn shutdown(&mut self) {
        let timeout = self.config.request_timeout.min(Duration::from_millis(500));
        let _ = self.request_with_timeout("shutdown", Value::Null, timeout);
        let _ = self.notify("exit", Value::Null);
        self.terminate();
    }

    fn request_with_timeout(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AnalysisError> {
        let original = self.config.request_timeout;
        self.config.request_timeout = timeout;
        let result = self.request(method, params);
        self.config.request_timeout = original;
        result
    }

    fn terminate(&mut self) {
        if self.terminated {
            return;
        }
        self.terminated = true;
        let _ = self.requests.send(WorkerRequest::Shutdown);
        if let Some(child) = self.child.direct_child() {
            #[cfg(unix)]
            {
                let process_group = child.id() as i32;
                unsafe {
                    // Child::kill only targets the direct process. Signal its
                    // process group so trusted-local descendants are cleaned up.
                    libc::kill(-process_group, libc::SIGTERM);
                }
                let grace_deadline = Instant::now() + Duration::from_millis(150);
                let mut process_group_exists = true;
                while Instant::now() < grace_deadline {
                    unsafe {
                        if libc::kill(-process_group, 0) != 0
                            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                        {
                            process_group_exists = false;
                            break;
                        }
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                if process_group_exists {
                    unsafe {
                        libc::kill(-process_group, libc::SIGKILL);
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            // Job handles are created with KILL_ON_JOB_CLOSE.
            drop(self.job.take());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        if let Some(stderr) = self.stderr.take() {
            if let Ok(captured) = stderr.join() {
                self.stderr_tail = captured;
            }
        }
    }
}

impl Drop for LspProcess {
    fn drop(&mut self) {
        if !self.terminated {
            self.shutdown();
        }
    }
}

impl SourceLspClient for LspProcess {
    fn request(&mut self, method: &str, params: Value) -> Result<Value, AnalysisError> {
        LspProcess::request(self, method, params)
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), AnalysisError> {
        LspProcess::notify(self, method, params)
    }

    fn wait_for_document_ready(&mut self, uri: &str) -> Result<(), AnalysisError> {
        LspProcess::wait_for_document_ready(self, uri)
    }

    fn take_diagnostics(
        &self,
        workspace_root: &Path,
        limit: usize,
        output: &mut Vec<AnalysisDiagnostic>,
    ) {
        LspProcess::take_diagnostics(self, workspace_root, limit, output)
    }

    fn supports_hover(&self) -> bool {
        self.hover_supported
    }

    fn supports_definition(&self) -> bool {
        self.definition_supported
    }

    fn shutdown(&mut self) {
        LspProcess::shutdown(self)
    }
}

fn spawn_writer(
    mut writer: Box<dyn Write + Send>,
    receiver: Receiver<WorkerRequest>,
    responses: Receiver<RpcMessage>,
    max_bytes: usize,
) -> JoinHandle<()> {
    let (writer_stop_tx, writer_stop_rx) = mpsc::channel::<()>();
    let worker = thread::spawn(move || {
        let mut pending = std::collections::HashMap::<u64, Sender<Result<Value, String>>>::new();
        loop {
            loop {
                match responses.try_recv() {
                    Ok(message) => {
                        let Some(id) = message.id else {
                            for (_, sender) in pending.drain() {
                                let _ = sender.send(Err("LSP response has no id".into()));
                            }
                            return;
                        };
                        let Some(sender) = pending.remove(&id) else {
                            for (_, sender) in pending.drain() {
                                let _ = sender.send(Err(format!("unknown LSP response id {id}")));
                            }
                            return;
                        };
                        let result = match (message.result, message.error) {
                            (Some(result), _) => Ok(result),
                            (_, Some(error)) => Err(error.to_string()),
                            _ => Err("response has neither result nor error".into()),
                        };
                        let _ = sender.send(result);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) if pending.is_empty() => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        for (_, sender) in pending.drain() {
                            let _ = sender.send(Err("LSP process closed stdout".into()));
                        }
                        return;
                    }
                }
            }
            if writer_stop_rx.try_recv().is_ok() {
                break;
            }
            match receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(WorkerRequest::Rpc {
                    id,
                    method,
                    params,
                    response,
                }) => {
                    pending.insert(id, response);
                    let body = json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params});
                    if write_frame(&mut writer, &body, max_bytes).is_err() {
                        for (_, sender) in pending.drain() {
                            let _ = sender.send(Err("failed to write LSP request".into()));
                        }
                        break;
                    }
                }
                Ok(WorkerRequest::Notify { method, params }) => {
                    if write_frame(
                        &mut writer,
                        &json!({"jsonrpc":"2.0", "method":method, "params":params}),
                        max_bytes,
                    )
                    .is_err()
                    {
                        for (_, sender) in pending.drain() {
                            let _ = sender.send(Err("failed to write LSP notification".into()));
                        }
                        break;
                    }
                }
                Ok(WorkerRequest::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        for (_, sender) in pending {
            let _ = sender.send(Err("LSP process stopped".into()));
        }
    });
    let _ = writer_stop_tx;
    worker
}

fn spawn_reader(
    stdout: Box<dyn Read + Send>,
    responses: Sender<RpcMessage>,
    notifications: mpsc::SyncSender<RpcMessage>,
    max_bytes: usize,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        while let Ok(Some(body)) = read_frame(&mut reader, max_bytes) {
            let Ok(parsed) = parse_rpc_message(&body) else {
                break;
            };
            let sent = if parsed.method.is_some() {
                match notifications.try_send(parsed) {
                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => true,
                    Err(mpsc::TrySendError::Disconnected(_)) => false,
                }
            } else {
                responses.send(parsed).is_ok()
            };
            if !sent {
                break;
            }
        }
        drop(responses);
        drop(notifications);
    })
}

fn parse_rpc_message(body: &[u8]) -> Result<RpcMessage, ()> {
    let value = serde_json::from_slice::<Value>(body).map_err(|_| ())?;
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(());
    }
    Ok(RpcMessage {
        id: value.get("id").and_then(Value::as_u64),
        method: value
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string),
        result: value.get("result").cloned(),
        error: value.get("error").cloned(),
        params: value.get("params").cloned(),
    })
}

pub(crate) fn write_frame(
    writer: &mut impl Write,
    body: &Value,
    max_bytes: usize,
) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(body).map_err(std::io::Error::other)?;
    if bytes.len() > max_bytes.min(MAX_MESSAGE_BYTES) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "outgoing LSP message too large",
        ));
    }
    write!(writer, "Content-Length: {}\r\n\r\n", bytes.len())?;
    writer.write_all(&bytes)?;
    writer.flush()
}

pub(crate) fn read_frame(
    reader: &mut impl BufRead,
    max_bytes: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut length = None;
    let mut header_total = 0;
    loop {
        let remaining = MAX_HEADER_BYTES.saturating_sub(header_total);
        let mut line = Vec::with_capacity(remaining.min(256));
        let read = (&mut *reader)
            .take((remaining as u64).saturating_add(1))
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            if header_total == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "incomplete LSP header",
            ));
        }
        header_total = header_total.saturating_add(read);
        if header_total > MAX_HEADER_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "LSP header too large",
            ));
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        let line = std::str::from_utf8(&line).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF-8 LSP header")
        })?;
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if length.is_some() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "duplicate Content-Length",
                    ));
                }
                length = Some(value.trim().parse::<usize>().map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid Content-Length")
                })?);
            }
        }
    }
    let length = length.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "missing Content-Length")
    })?;
    if length > max_bytes.min(MAX_MESSAGE_BYTES) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "LSP message too large",
        ));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

fn file_uri(path: &Path) -> Result<String, AnalysisError> {
    let canonical = path.canonicalize().map_err(|error| AnalysisError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    })?;
    let mut encoded = String::new();
    for byte in canonical.to_string_lossy().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            encoded.push(char::from(*byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    Ok(format!("file://{encoded}"))
}

fn local_path_from_file_uri(uri: &str) -> Option<PathBuf> {
    let encoded = uri.strip_prefix("file://")?;
    if !encoded.starts_with('/') {
        return None;
    }
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            decoded.push((hex_value(high)? << 4) | hex_value(low)?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(decoded).ok()?))
}

fn diagnostic_path_from_uri(uri: &str, workspace_root: &Path) -> Option<PathBuf> {
    let workspace_root = workspace_root.canonicalize().ok()?;
    let path = local_path_from_file_uri(uri)?.canonicalize().ok()?;
    path.starts_with(workspace_root).then_some(path)
}

fn definition_span_from_response(response: &Value, workspace_root: &Path) -> Option<SourceSpan> {
    let workspace_root = workspace_root.canonicalize().ok()?;
    if let Some(locations) = response.as_array() {
        locations
            .iter()
            .find_map(|location| definition_span_from_location(location, &workspace_root))
    } else {
        definition_span_from_location(response, &workspace_root)
    }
}

fn definition_span_from_location(location: &Value, workspace_root: &Path) -> Option<SourceSpan> {
    let uri = location
        .get("targetUri")
        .or_else(|| location.get("uri"))?
        .as_str()?;
    let path = diagnostic_path_from_uri(uri, workspace_root)?;
    let metadata = path.metadata().ok()?;
    if metadata.len() > MAX_SOURCE_DOCUMENT_BYTES as u64 {
        return None;
    }
    let source_text = std::fs::read_to_string(&path).ok()?;
    let range = location
        .get("targetSelectionRange")
        .or_else(|| location.get("range"))
        .or_else(|| location.get("targetRange"))?;
    let (start, end) = positions_from_range(range, &source_text)?;
    let relative_path = path.strip_prefix(workspace_root).ok()?;
    Some(SourceSpan::new(relative_path, start, Some(end)))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn resolve_executable(executable: &str, workspace_root: &Path) -> Result<PathBuf, AnalysisError> {
    let executable_path = Path::new(executable);
    let resolved = if executable_path.is_absolute() || executable_path.components().count() > 1 {
        let candidate = if executable_path.is_absolute() {
            executable_path.to_path_buf()
        } else {
            workspace_root.join(executable_path)
        };
        candidate.canonicalize()
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let candidate = std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(executable_path))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| AnalysisError::BackendUnavailable {
                backend: "lsp".into(),
                message: "configured executable was not found on PATH".into(),
            })?;
        candidate.canonicalize()
    };
    resolved.map_err(|error| AnalysisError::BackendUnavailable {
        backend: "lsp".into(),
        message: format!("unable to resolve configured executable: {error}"),
    })
}

fn unavailable(language: &str, message: &str) -> AnalysisError {
    AnalysisError::BackendUnavailable {
        backend: format!("lsp-{language}"),
        message: message.to_string(),
    }
}

fn protocol_error(message: &str) -> AnalysisError {
    AnalysisError::Parse {
        backend: "lsp-json-rpc".to_string(),
        message: message.to_string(),
    }
}

fn initialize_server_identity(initialized: &Value) -> String {
    let Some(server_info) = initialized.get("serverInfo") else {
        return "unreported".into();
    };
    let Some(name) = server_info.get("name").and_then(Value::as_str) else {
        return "unreported".into();
    };
    let version = server_info
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name.is_empty()
        || name.len() > MAX_SERVER_INFO_FIELD_BYTES
        || version.len() > MAX_SERVER_INFO_FIELD_BYTES
    {
        return "unreported".into();
    }
    let mut identity = Vec::with_capacity(name.len() + version.len() + 1);
    identity.extend_from_slice(name.as_bytes());
    identity.push(0);
    identity.extend_from_slice(version.as_bytes());
    format!("reported-{}", hash_bytes(&identity))
}

fn initialize_capability_identity(initialized: &Value) -> String {
    let Some(capabilities) = initialized.get("capabilities").and_then(Value::as_object) else {
        return "unreported".into();
    };
    let supported = |name: &str| {
        capabilities
            .get(name)
            .is_some_and(|capability| !capability.is_null() && capability != false)
    };
    let identity = format!(
        "documentSymbol={};hover={};definition={}",
        supported("documentSymbolProvider"),
        supported("hoverProvider"),
        supported("definitionProvider"),
    );
    format!("reported-{}", hash_bytes(identity.as_bytes()))
}

pub struct LspSnapshotProvider {
    config: LspServerConfig,
    execution: LspExecutionMode,
    process: Mutex<Option<LspProcess>>,
}

impl LspSnapshotProvider {
    pub fn new_trusted_local(config: LspServerConfig) -> Self {
        Self {
            config,
            execution: LspExecutionMode::TrustedLocal,
            process: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn new(config: LspServerConfig) -> Self {
        Self::new_trusted_local(config)
    }

    pub fn from_settings(
        settings: &SourceDocsSettings,
        language: SourceLanguage,
        source_root: &Path,
    ) -> Result<Self, AnalysisError> {
        let language_key = language.to_string();
        let read_only_roots = settings
            .lsp_read_only_roots_for(&language_key)
            .map_err(AnalysisError::InvalidRequest)?;
        let config = LspServerConfig::from_settings(settings, language, source_root)?;
        let sandbox_mode = settings.effective_lsp_sandbox_mode();
        if sandbox_mode == SourceSandboxMode::ProtectedLsp && read_only_roots.is_empty() {
            return Err(unavailable(
                &language.to_string(),
                "protected-lsp requires explicit read-only toolchain roots",
            ));
        }
        let execution = match sandbox_mode {
            SourceSandboxMode::TrustedLocal => LspExecutionMode::TrustedLocal,
            SourceSandboxMode::ProtectedLsp => {
                #[cfg(all(
                    feature = "source-sandbox",
                    any(target_os = "linux", target_os = "macos")
                ))]
                {
                    LspExecutionMode::ProtectedLsp {
                        engine: settings.lsp_sandbox_engine,
                        read_only_roots,
                        environment: settings
                            .lsp_sandbox_environment_entries()
                            .map_err(AnalysisError::InvalidRequest)?,
                        mxc_config: settings.lsp_mxc_config.clone(),
                    }
                }
                #[cfg(not(all(
                    feature = "source-sandbox",
                    any(target_os = "linux", target_os = "macos")
                )))]
                {
                    return Err(unavailable(
                        &language.to_string(),
                        "protected-lsp requires source-sandbox on Linux or macOS",
                    ));
                }
            }
            SourceSandboxMode::Off => {
                return Err(unavailable(
                    &language.to_string(),
                    "set source_lsp_sandbox to trusted-local or protected-lsp to enable startup",
                ));
            }
        };
        Ok(Self {
            config,
            execution,
            process: Mutex::new(None),
        })
    }

    fn configuration_identity(&self, request: &SourceAnalysisRequest) -> String {
        self.configuration_identity_for_profile(request, CLIENT_CAPABILITY_PROFILE)
    }

    fn configuration_identity_for_profile(
        &self,
        request: &SourceAnalysisRequest,
        capability_profile: &str,
    ) -> String {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(request.cache_identity().as_bytes());
        bytes.extend_from_slice(capability_profile.as_bytes());
        bytes.extend_from_slice(self.config.language.to_string().as_bytes());
        bytes.extend_from_slice(self.config.workspace_root.to_string_lossy().as_bytes());
        bytes.extend_from_slice(&self.config.request_timeout.as_millis().to_le_bytes());
        bytes.extend_from_slice(&(self.config.max_message_bytes as u64).to_le_bytes());
        if self.config.language == SourceLanguage::Lean {
            bytes.extend_from_slice(
                crate::source_analysis::lean_workspace_config_hash(&self.config.workspace_root)
                    .as_bytes(),
            );
        }
        for argument in &self.config.command {
            bytes.extend_from_slice(argument.as_bytes());
            bytes.push(0);
        }
        for (key, value) in &self.config.environment {
            bytes.extend_from_slice(key.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(0);
        }
        match &self.execution {
            LspExecutionMode::TrustedLocal => bytes.extend_from_slice(b"trusted-local"),
            LspExecutionMode::ProtectedLsp {
                engine,
                read_only_roots,
                environment,
                mxc_config,
            } => {
                bytes.extend_from_slice(b"protected-lsp:");
                bytes.extend_from_slice(format!("{engine:?}").as_bytes());
                bytes.extend_from_slice(format!("{:?}", mxc_config.containment).as_bytes());
                bytes.extend_from_slice(format!("procfs={}", mxc_config.mount_procfs).as_bytes());
                bytes
                    .extend_from_slice(format!("mxc-timeout={}", mxc_config.timeout_ms).as_bytes());
                bytes.extend_from_slice(format!("egress={:?}", mxc_config.egress).as_bytes());
                bytes.extend_from_slice(format!("ingress={:?}", mxc_config.ingress).as_bytes());
                bytes.extend_from_slice(
                    format!("loopback={:?}", mxc_config.host_loopback).as_bytes(),
                );
                bytes.extend_from_slice(
                    format!("sandbox-off={}", sandboxing_disabled_by_env()).as_bytes(),
                );
                for root in read_only_roots {
                    bytes.extend_from_slice(root.to_string_lossy().as_bytes());
                    bytes.push(0);
                }
                for root in mxc_config
                    .readwrite_paths
                    .iter()
                    .chain(&mxc_config.denied_paths)
                {
                    bytes.extend_from_slice(root.to_string_lossy().as_bytes());
                    bytes.push(0);
                }
                for (key, value) in environment {
                    bytes.extend_from_slice(key.as_bytes());
                    bytes.push(b'=');
                    bytes.extend_from_slice(value.as_bytes());
                    bytes.push(0);
                }
            }
        }
        hash_bytes(&bytes)
    }

    fn cache_identity_with_server(
        &self,
        request: &SourceAnalysisRequest,
        server_identity: &str,
        server_capability_identity: &str,
    ) -> String {
        format!(
            "lsp:{}:server={server_identity}:capabilities={server_capability_identity}",
            self.configuration_identity(request)
        )
    }

    fn source_paths(&self, request: &SourceAnalysisRequest) -> Result<Vec<PathBuf>, AnalysisError> {
        if !request.source_root.is_absolute() {
            return Err(AnalysisError::InvalidRequest(
                "LSP source root must be absolute".into(),
            ));
        }
        let workspace_root =
            self.config
                .workspace_root
                .canonicalize()
                .map_err(|error| AnalysisError::Io {
                    path: self.config.workspace_root.display().to_string(),
                    message: error.to_string(),
                })?;
        let source_root =
            request
                .source_root
                .canonicalize()
                .map_err(|error| AnalysisError::Io {
                    path: request.source_root.display().to_string(),
                    message: error.to_string(),
                })?;
        if !source_root.starts_with(&workspace_root) {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP source root {} is outside workspace root {}",
                source_root.display(),
                workspace_root.display()
            )));
        }
        let mut paths = if request.selected.is_empty() {
            if source_root.is_file() {
                vec![source_root.clone()]
            } else {
                collect_source_files(&source_root, self.config.language)?
            }
        } else {
            request
                .selected
                .iter()
                .map(|path| {
                    if path.is_absolute() {
                        path.clone()
                    } else {
                        source_root.join(path)
                    }
                })
                .collect()
        };
        paths.retain(|path| match self.config.language {
            SourceLanguage::Rust => path.extension().is_some_and(|ext| ext == "rs"),
            SourceLanguage::Lean => path.extension().is_some_and(|ext| ext == "lean"),
            SourceLanguage::Python => path.extension().is_some_and(|ext| ext == "py"),
        });
        if paths.is_empty() && source_root.is_dir() {
            paths = collect_source_files(&source_root, self.config.language)?;
        }
        paths.sort();
        paths.dedup();
        if paths.len() > MAX_SOURCE_FILES {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP request selects {} files; limit is {MAX_SOURCE_FILES}",
                paths.len()
            )));
        }
        if paths.is_empty() {
            return Err(AnalysisError::InvalidRequest(
                "no supported source files selected for LSP".into(),
            ));
        }
        for path in &paths {
            let canonical = path.canonicalize().map_err(|error| AnalysisError::Io {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
            if !canonical.starts_with(&workspace_root) {
                return Err(AnalysisError::InvalidRequest(format!(
                    "LSP source file {} is outside workspace root {}",
                    canonical.display(),
                    workspace_root.display()
                )));
            }
            let metadata = canonical.metadata().map_err(|error| AnalysisError::Io {
                path: canonical.display().to_string(),
                message: error.to_string(),
            })?;
            if metadata.len() > MAX_SOURCE_DOCUMENT_BYTES as u64 {
                return Err(AnalysisError::InvalidRequest(format!(
                    "LSP source file {} exceeds the {MAX_SOURCE_DOCUMENT_BYTES}-byte document limit",
                    canonical.display()
                )));
            }
        }
        Ok(paths)
    }

    fn analyze_with_process(
        &self,
        process: &mut LspProcess,
        request: &SourceAnalysisRequest,
    ) -> Result<AnalysisSnapshot, AnalysisError> {
        let paths = self.source_paths(request)?;

        let mut declarations = Vec::new();
        let mut diagnostics = Vec::new();
        let mut truncated = false;
        let mut hover_requests = 0usize;
        let mut hover_limit_reached = false;
        let mut definition_requests = 0usize;
        let mut definition_limit_reached = false;
        for path in &paths {
            let remaining =
                MAX_DIAGNOSTICS.saturating_sub(declarations.len() + diagnostics.len() + 1);
            if remaining == 0 {
                truncated = true;
                break;
            }
            let hover_budget = MAX_HOVER_REQUESTS.saturating_sub(hover_requests);
            let definition_budget = MAX_DEFINITION_REQUESTS.saturating_sub(definition_requests);
            let (
                mut found,
                mut reported,
                file_truncated,
                file_hover_requests,
                file_hover_limit,
                file_definition_requests,
                file_definition_limit,
            ) = self.analyze_file(
                process,
                request,
                path,
                remaining,
                hover_budget,
                definition_budget,
            )?;
            declarations.append(&mut found);
            diagnostics.append(&mut reported);
            hover_requests = hover_requests.saturating_add(file_hover_requests);
            hover_limit_reached |= file_hover_limit;
            definition_requests = definition_requests.saturating_add(file_definition_requests);
            definition_limit_reached |= file_definition_limit;
            if file_truncated {
                truncated = true;
                break;
            }
        }
        if truncated {
            diagnostics.push(AnalysisDiagnostic {
                severity: DiagnosticSeverity::Warning,
                backend: "lsp".into(),
                message: format!("LSP snapshot truncated at the {MAX_DIAGNOSTICS}-item limit"),
                source: None,
                declaration: None,
            });
        }
        if hover_limit_reached && declarations.len() + diagnostics.len() < MAX_DIAGNOSTICS {
            diagnostics.push(AnalysisDiagnostic {
                severity: DiagnosticSeverity::Info,
                backend: "lsp".into(),
                message: format!(
                    "hover enrichment stopped at the {MAX_HOVER_REQUESTS}-request limit"
                ),
                source: None,
                declaration: None,
            });
        }
        if definition_limit_reached && declarations.len() + diagnostics.len() < MAX_DIAGNOSTICS {
            diagnostics.push(AnalysisDiagnostic {
                severity: DiagnosticSeverity::Info,
                backend: "lsp".into(),
                message: format!(
                    "definition enrichment stopped at the {MAX_DEFINITION_REQUESTS}-request limit"
                ),
                source: None,
                declaration: None,
            });
        }
        let mut seen_ids = HashSet::new();
        for declaration in &mut declarations {
            if !seen_ids.insert(declaration.id.clone()) {
                let disambiguator = hash_bytes(
                    format!(
                        "{}:{}:{}",
                        declaration.source.path,
                        declaration.source.start.line,
                        declaration.source.start.column
                    )
                    .as_bytes(),
                );
                declaration.id = format!("{}:{}", declaration.id, disambiguator);
                seen_ids.insert(declaration.id.clone());
            }
        }
        let source_hash = hash_paths(&paths)?;
        let mut snapshot = AnalysisSnapshot::new(
            self.config.language,
            "lsp",
            "json-rpc-2.0",
            &request.source_root,
            source_hash,
            declarations,
            diagnostics,
        );
        snapshot.backend_kind = SourceBackendKind::Lsp;
        snapshot.request_identity = request.cache_identity();
        snapshot.provider_identity = self.cache_identity_with_server(
            request,
            &process.server_identity,
            &process.server_capability_identity,
        );
        Ok(snapshot)
    }

    /// Query raw nested LSP `textDocument/documentSymbol` trees per source file.
    pub fn document_symbol_trees(
        &self,
        request: &SourceAnalysisRequest,
    ) -> Result<Vec<LspFileSymbolTree>, AnalysisError> {
        let paths = self.source_paths(request)?;
        let mut guard = self.process.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = Some(LspProcess::start(self.config.clone(), self.execution.clone())?);
        }
        let process = guard.as_mut().expect("LSP process initialized");
        let server_identity = process.server_identity.clone();
        let mut out = Vec::with_capacity(paths.len());
        let language_id = match self.config.language {
            SourceLanguage::Rust => "rust",
            SourceLanguage::Lean => "lean4",
            SourceLanguage::Python => "python",
        };
        for path in &paths {
            let uri = file_uri(path)?;
            let mut text = String::new();
            std::fs::File::open(path)
                .and_then(|file| {
                    file.take((MAX_SOURCE_DOCUMENT_BYTES as u64) + 1)
                        .read_to_string(&mut text)
                })
                .map_err(|error| AnalysisError::Io {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            if text.len() > MAX_SOURCE_DOCUMENT_BYTES {
                return Err(AnalysisError::InvalidRequest(format!(
                    "LSP source file exceeds the {MAX_SOURCE_DOCUMENT_BYTES}-byte document limit"
                )));
            }
            process.notify(
                "textDocument/didOpen",
                json!({
                    "textDocument": {"uri": uri, "languageId": language_id, "version": 1, "text": text}
                }),
            )?;
            process.wait_for_document_ready(&uri)?;
            let symbols = process.request(
                "textDocument/documentSymbol",
                json!({"textDocument": {"uri": uri}}),
            )?;
            let _ = process.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
            let items = symbols
                .as_array()
                .ok_or_else(|| protocol_error("documentSymbol result is not an array"))?;
            out.push(LspFileSymbolTree {
                path: path.clone(),
                server_identity: (!server_identity.is_empty()).then(|| server_identity.clone()),
                symbols: items.clone(),
            });
        }
        Ok(out)
    }

    /// Opt-in `$/lean/rpc/*` probe to inspect elaborated Lean declaration
    /// semantics (`has_sorry`, `used_constants`). Returns `Ok(None)` when the
    /// language server does not expose `$/lean/rpc/connect`.
    pub fn probe_lean_rpc(
        &self,
        source_path: &Path,
        declarations: &[String],
    ) -> Result<Option<Vec<leanblueprintrs::RpcDeclarationSemantics>>, AnalysisError> {
        if self.config.language != SourceLanguage::Lean {
            return Err(AnalysisError::InvalidRequest(
                "probe_lean_rpc requires a Lean LSP provider".into(),
            ));
        }
        let canonical = source_path.canonicalize().map_err(|e| AnalysisError::Io {
            path: source_path.display().to_string(),
            message: e.to_string(),
        })?;
        let workspace_root =
            self.config
                .workspace_root
                .canonicalize()
                .map_err(|e| AnalysisError::Io {
                    path: self.config.workspace_root.display().to_string(),
                    message: e.to_string(),
                })?;
        if !canonical.starts_with(&workspace_root) {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP source file {} is outside workspace root {}",
                canonical.display(),
                workspace_root.display()
            )));
        }
        let uri = file_uri(&canonical)?;
        let mut guard = self.process.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = Some(LspProcess::start(self.config.clone(), self.execution.clone())?);
        }
        let process = guard.as_mut().expect("LSP process initialized");
        let text = std::fs::read_to_string(&canonical).map_err(|e| AnalysisError::Io {
            path: canonical.display().to_string(),
            message: e.to_string(),
        })?;
        process.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {"uri": uri, "languageId": "lean4", "version": 1, "text": text}
            }),
        )?;
        process.wait_for_document_ready(&uri)?;
        let connect = match process.request("$/lean/rpc/connect", json!({ "uri": uri })) {
            Ok(val) => val,
            Err(_) => {
                let _ = process.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
                return Ok(None);
            }
        };
        let Some(session_id) = connect.get("sessionId").and_then(Value::as_str) else {
            let _ = process.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
            return Ok(None);
        };
        let call_result = process.request(
            "$/lean/rpc/call",
            json!({
                "sessionId": session_id,
                "method": "Lean.Blueprint.getDeclarations",
                "params": { "uri": uri, "declarations": declarations }
            }),
        );
        let _ = process.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
        let Ok(value) = call_result else {
            return Ok(None);
        };
        let Some(items) = value.as_array() else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(decl_name) = item.get("declName").and_then(Value::as_str) else {
                continue;
            };
            let has_sorry = item
                .get("hasSorry")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let used_constants = item
                .get("usedConstants")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            out.push(leanblueprintrs::RpcDeclarationSemantics {
                decl_name: decl_name.to_string(),
                has_sorry,
                used_constants,
            });
        }
        Ok(Some(out))
    }

    fn analyze_file(
        &self,
        process: &mut dyn SourceLspClient,
        request: &SourceAnalysisRequest,
        path: &Path,
        item_limit: usize,
        hover_limit: usize,
        definition_limit: usize,
    ) -> Result<AnalyzeFileResult, AnalysisError> {
        let uri = file_uri(path)?;
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|file| {
                file.take((MAX_SOURCE_DOCUMENT_BYTES as u64) + 1)
                    .read_to_string(&mut text)
            })
            .map_err(|error| AnalysisError::Io {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
        if text.len() > MAX_SOURCE_DOCUMENT_BYTES {
            return Err(AnalysisError::InvalidRequest(format!(
                "LSP source file exceeds the {MAX_SOURCE_DOCUMENT_BYTES}-byte document limit"
            )));
        }
        let language_id = match self.config.language {
            SourceLanguage::Rust => "rust",
            SourceLanguage::Lean => "lean4",
            SourceLanguage::Python => "python",
        };
        process.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {"uri":uri, "languageId":language_id, "version":1, "text":text}
            }),
        )?;
        process.wait_for_document_ready(&uri)?;
        let symbols = process.request(
            "textDocument/documentSymbol",
            json!({"textDocument":{"uri":uri}}),
        )?;
        let mut declarations = Vec::new();
        let mut diagnostics = Vec::new();
        process.take_diagnostics(&self.config.workspace_root, item_limit, &mut diagnostics);
        let mut stack = Vec::new();
        let items = symbols
            .as_array()
            .ok_or_else(|| protocol_error("documentSymbol result is not an array"))?;
        for item in items {
            stack.push((item.clone(), None::<String>));
        }
        let mut truncated = false;
        let mut hover_requests = 0usize;
        let mut hover_limit_reached = false;
        let mut definition_requests = 0usize;
        let mut definition_limit_reached = false;
        let hover_supported = process.supports_hover();
        let definition_supported = process.supports_definition();
        while let Some((item, parent)) = stack.pop() {
            if declarations.len() + diagnostics.len() >= item_limit {
                truncated = true;
                break;
            }
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                diagnostics.push(unsupported_symbol(path, "symbol has no name"));
                continue;
            };
            let Some(range) = item.get("range") else {
                diagnostics.push(unsupported_symbol(path, "symbol has no range"));
                continue;
            };
            let Some((start, end)) = positions_from_range(range, &text) else {
                diagnostics.push(unsupported_symbol(path, "symbol range is malformed"));
                continue;
            };
            let separator = match self.config.language {
                SourceLanguage::Rust => "::",
                _ => ".",
            };
            let qualified_name = parent.as_ref().map_or_else(
                || name.to_string(),
                |parent| format!("{parent}{separator}{name}"),
            );
            let kind = item.get("kind").and_then(Value::as_u64).and_then(lsp_kind);
            let Some(kind) = kind else {
                diagnostics.push(unsupported_symbol(
                    path,
                    &format!("unsupported symbol kind for {qualified_name}"),
                ));
                continue;
            };
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(normalize_text);
            let mut documentation = item
                .get("documentation")
                .and_then(|value| {
                    value
                        .as_str()
                        .or_else(|| value.get("value").and_then(Value::as_str))
                })
                .map(normalize_text)
                .unwrap_or_default();
            let symbol_position = item
                .get("selectionRange")
                .and_then(|selection_range| selection_range.get("start"))
                .or_else(|| range.get("start"))
                .cloned();
            if documentation.is_empty() && hover_supported {
                if hover_requests >= hover_limit {
                    hover_limit_reached = true;
                } else if let Some(position) = symbol_position.as_ref() {
                    hover_requests += 1;
                    let hover = process.request(
                        "textDocument/hover",
                        json!({"textDocument":{"uri":uri}, "position":position}),
                    )?;
                    documentation = hover_documentation(&hover).unwrap_or_default();
                }
            }
            let definition_span = if definition_supported {
                if definition_requests >= definition_limit {
                    definition_limit_reached = true;
                    None
                } else if let Some(position) = symbol_position.as_ref() {
                    definition_requests += 1;
                    let definition = process.request(
                        "textDocument/definition",
                        json!({"textDocument":{"uri":uri}, "position":position}),
                    )?;
                    definition_span_from_response(&definition, &self.config.workspace_root)
                } else {
                    None
                }
            } else {
                None
            };
            let (signature, type_text) = match kind {
                DeclarationKind::Function | DeclarationKind::Method => (detail.clone(), None),
                _ => (None, detail.clone()),
            };
            let span_path = path
                .canonicalize()
                .ok()
                .and_then(|canonical| {
                    let root = self.config.workspace_root.canonicalize().ok()?;
                    let rel = canonical.strip_prefix(root).ok()?;
                    (!rel.as_os_str().is_empty()).then(|| PathBuf::from(normalize_path(rel)))
                })
                .unwrap_or_else(|| path.to_path_buf());
            let mut declaration = SourceDeclaration::new(
                self.config.language,
                "lsp",
                &qualified_name,
                separator,
                kind,
                signature,
                type_text,
                documentation,
                Visibility::Unknown,
                SourceSpan::new(&span_path, start, Some(end)),
            );
            declaration.attributes.insert("lsp:uri".into(), uri.clone());
            if symbol_is_test_function(
                &item,
                name,
                parent.as_deref(),
                &text,
                start,
                end,
                self.config.language,
            ) {
                declaration
                    .attributes
                    .insert("lsp:is_test".into(), "true".into());
            }
            if let Some(span) = definition_span {
                declaration
                    .attributes
                    .insert("lsp:definition_path".into(), span.path);
                declaration.attributes.insert(
                    "lsp:definition_start_line".into(),
                    span.start.line.to_string(),
                );
                declaration.attributes.insert(
                    "lsp:definition_start_column".into(),
                    span.start.column.to_string(),
                );
                if let Some(end) = span.end {
                    declaration
                        .attributes
                        .insert("lsp:definition_end_line".into(), end.line.to_string());
                    declaration
                        .attributes
                        .insert("lsp:definition_end_column".into(), end.column.to_string());
                }
            }
            if let Some(selection_range) = item.get("selectionRange") {
                if let Some((selection_start, selection_end)) =
                    positions_from_range(selection_range, &text)
                {
                    declaration.attributes.insert(
                        "lsp:selection_start".into(),
                        format!("{}:{}", selection_start.line, selection_start.column),
                    );
                    declaration.attributes.insert(
                        "lsp:selection_end".into(),
                        format!("{}:{}", selection_end.line, selection_end.column),
                    );
                }
            }
            declarations.push(declaration.clone());
            let children = item
                .get("children")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for child in children.into_iter().rev() {
                stack.push((child, Some(declaration.qualified_name.clone())));
            }
        }
        process.notify("textDocument/didClose", json!({"textDocument":{"uri":uri}}))?;
        let remaining = item_limit.saturating_sub(declarations.len() + diagnostics.len());
        process.take_diagnostics(&self.config.workspace_root, remaining, &mut diagnostics);
        truncated |= !stack.is_empty();
        let _ = request;
        Ok((
            declarations,
            diagnostics,
            truncated,
            hover_requests,
            hover_limit_reached,
            definition_requests,
            definition_limit_reached,
        ))
    }
}

impl SourceSnapshotProvider for LspSnapshotProvider {
    fn analyze(&self, request: &SourceAnalysisRequest) -> Result<AnalysisSnapshot, AnalysisError> {
        self.source_paths(request)?;
        let mut slot = self
            .process
            .lock()
            .map_err(|_| protocol_error("LSP session lock poisoned"))?;
        let mut process = match slot.take() {
            Some(process) => process,
            None => LspProcess::start(self.config.clone(), self.execution.clone())?,
        };
        match self.analyze_with_process(&mut process, request) {
            Ok(snapshot) => {
                *slot = Some(process);
                Ok(snapshot)
            }
            Err(error) => {
                SourceLspClient::shutdown(&mut process);
                Err(error)
            }
        }
    }

    fn prepare_for_cache(&self) -> Result<(), AnalysisError> {
        let mut slot = self
            .process
            .lock()
            .map_err(|_| protocol_error("LSP session lock poisoned"))?;
        if slot.is_none() {
            *slot = Some(LspProcess::start(
                self.config.clone(),
                self.execution.clone(),
            )?);
        }
        Ok(())
    }

    fn backend_kind(&self) -> SourceBackendKind {
        SourceBackendKind::Lsp
    }

    fn cache_identity(&self, request: &SourceAnalysisRequest) -> String {
        let (server_identity, server_capability_identity) = self
            .process
            .lock()
            .ok()
            .and_then(|process| {
                process.as_ref().map(|process| {
                    (
                        process.server_identity.clone(),
                        process.server_capability_identity.clone(),
                    )
                })
            })
            .unwrap_or_else(|| ("unreported".into(), "unreported".into()));
        self.cache_identity_with_server(request, &server_identity, &server_capability_identity)
    }

    fn source_hash(
        &self,
        request: &SourceAnalysisRequest,
        _language: SourceLanguage,
    ) -> Result<String, AnalysisError> {
        let paths = self.source_paths(request)?;
        hash_paths(&paths)
    }
}

fn hash_paths(paths: &[PathBuf]) -> Result<String, AnalysisError> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend(std::fs::read(path).map_err(|error| AnalysisError::Io {
            path: path.display().to_string(),
            message: error.to_string(),
        })?);
    }
    Ok(hash_bytes(&bytes))
}

fn collect_source_files(
    root: &Path,
    language: SourceLanguage,
) -> Result<Vec<PathBuf>, AnalysisError> {
    let mut files = Vec::new();
    let canonical_root = root.canonicalize().map_err(|error| AnalysisError::Io {
        path: root.display().to_string(),
        message: error.to_string(),
    })?;
    let mut pending = vec![canonical_root.clone()];
    let mut visited = HashSet::new();
    let mut entries_seen = 0usize;
    while let Some(directory) = pending.pop() {
        let canonical = directory
            .canonicalize()
            .map_err(|error| AnalysisError::Io {
                path: directory.display().to_string(),
                message: error.to_string(),
            })?;
        if !visited.insert(canonical.clone()) {
            continue;
        }
        let entries = std::fs::read_dir(&canonical).map_err(|error| AnalysisError::Io {
            path: canonical.display().to_string(),
            message: error.to_string(),
        })?;
        for entry in entries {
            entries_seen = entries_seen.saturating_add(1);
            if entries_seen > MAX_DIRECTORY_ENTRIES {
                return Err(AnalysisError::InvalidRequest(format!(
                    "LSP source tree exceeds the {MAX_DIRECTORY_ENTRIES}-entry scan limit"
                )));
            }
            let entry = entry.map_err(|error| AnalysisError::Io {
                path: canonical.display().to_string(),
                message: error.to_string(),
            })?;
            let file_type = entry.file_type().map_err(|error| AnalysisError::Io {
                path: entry.path().display().to_string(),
                message: error.to_string(),
            })?;
            let path = entry.path();
            let (candidate, target_type) = if file_type.is_symlink() {
                let Ok(target) = path.canonicalize() else {
                    continue;
                };
                if !target.starts_with(&canonical_root) {
                    continue;
                }
                let Ok(target_type) = target.metadata() else {
                    continue;
                };
                (target, target_type.file_type())
            } else {
                (path, file_type)
            };
            if target_type.is_dir() {
                let dir_name = candidate
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                if dir_name.starts_with('.')
                    || (language == SourceLanguage::Rust
                        && dir_name == "target"
                        && canonical == canonical_root)
                {
                    continue;
                }
                pending.push(candidate);
            } else if target_type.is_file()
                && match language {
                    SourceLanguage::Rust => candidate.extension().is_some_and(|ext| ext == "rs"),
                    SourceLanguage::Lean => {
                        candidate.extension().is_some_and(|ext| ext == "lean")
                            && !(canonical == canonical_root
                                && candidate.file_name().and_then(|name| name.to_str())
                                    == Some("lakefile.lean"))
                    }
                    SourceLanguage::Python => candidate.extension().is_some_and(|ext| ext == "py"),
                }
            {
                files.push(candidate);
                if files.len() > MAX_SOURCE_FILES {
                    return Err(AnalysisError::InvalidRequest(format!(
                        "LSP source tree exceeds the {MAX_SOURCE_FILES}-file limit"
                    )));
                }
            }
        }
    }
    Ok(files)
}

fn hash_bytes(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

fn lsp_kind(kind: u64) -> Option<DeclarationKind> {
    Some(match kind {
        2 => DeclarationKind::Module,
        3 => DeclarationKind::Namespace,
        4 => DeclarationKind::Module,
        5 => DeclarationKind::Class,
        6 => DeclarationKind::Method,
        7 => DeclarationKind::Field,
        8 => DeclarationKind::Field,
        9 => DeclarationKind::Method,
        10 => DeclarationKind::Enum,
        11 => DeclarationKind::Trait,
        12 => DeclarationKind::Function,
        13 => DeclarationKind::Other("variable".to_string()),
        14 => DeclarationKind::Constant,
        22 => DeclarationKind::Variant,
        23 => DeclarationKind::Struct,
        26 => DeclarationKind::Other("type_parameter".into()),
        _ => return None,
    })
}

fn positions_from_range(range: &Value, text: &str) -> Option<(SourcePosition, SourcePosition)> {
    let start = position(range.get("start")?, text)?;
    let end = position(range.get("end")?, text)?;
    Some((start, end))
}

fn position(value: &Value, text: &str) -> Option<SourcePosition> {
    let line_index = usize::try_from(value.get("line")?.as_u64()?).ok()?;
    let utf16_character = usize::try_from(value.get("character")?.as_u64()?).ok()?;
    let line = text.lines().nth(line_index)?;
    let byte_column = utf16_column_to_byte(line, utf16_character)?;
    let byte = text
        .lines()
        .take(line_index)
        .map(|line| line.len() + 1)
        .sum::<usize>()
        + byte_column;
    Some(SourcePosition {
        byte,
        line: line_index + 1,
        column: byte_column,
    })
}

fn utf16_column_to_byte(line: &str, column: usize) -> Option<usize> {
    let mut units = 0;
    for (byte_index, character) in line.char_indices() {
        if units == column {
            return Some(byte_index);
        }
        units += character.len_utf16();
        if units > column {
            return None;
        }
    }
    (units == column).then_some(line.len())
}

fn hover_documentation(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    let mut values = Vec::new();
    match contents {
        Value::String(value) => values.push(value.as_str()),
        Value::Object(object) => values.push(object.get("value")?.as_str()?),
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(value) => values.push(value.as_str()),
                    Value::Object(object) => {
                        if let Some(value) = object.get("value").and_then(Value::as_str) {
                            values.push(value);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => return None,
    }
    if values.iter().map(|value| value.len()).sum::<usize>() > MAX_HOVER_CONTENT_BYTES {
        return None;
    }
    let normalized = normalize_text(&values.join("\n\n"));
    (!normalized.is_empty() && normalized.len() <= MAX_HOVER_CONTENT_BYTES).then_some(normalized)
}

fn unsupported_symbol(path: &Path, message: &str) -> AnalysisDiagnostic {
    AnalysisDiagnostic {
        severity: DiagnosticSeverity::Warning,
        backend: "lsp".into(),
        message: message.to_string(),
        source: Some(SourceSpan::new(
            path,
            SourcePosition {
                byte: 0,
                line: 1,
                column: 0,
            },
            None,
        )),
        declaration: None,
    }
}

fn symbol_is_test_function(
    item: &Value,
    name: &str,
    parent: Option<&str>,
    text: &str,
    start: SourcePosition,
    end: SourcePosition,
    language: SourceLanguage,
) -> bool {
    if item.get("isTest").and_then(Value::as_bool).unwrap_or(false) {
        return true;
    }
    let Some(kind) = item.get("kind").and_then(Value::as_u64).and_then(lsp_kind) else {
        return false;
    };
    if !matches!(kind, DeclarationKind::Function | DeclarationKind::Method) {
        return false;
    }
    match language {
        SourceLanguage::Python => {
            name.starts_with("test_")
                || (name == "test"
                    && parent
                        .is_some_and(|p| p.rsplit('.').next().unwrap_or(p).starts_with("Test")))
        }
        SourceLanguage::Rust => {
            let lines: Vec<&str> = text.lines().collect();
            let start_idx = start.line.saturating_sub(1);
            let lookback_start = start_idx.saturating_sub(15);
            for idx in (lookback_start..=start_idx.min(lines.len().saturating_sub(1))).rev() {
                let trimmed = lines[idx].trim();
                if is_rust_test_attribute(trimmed) {
                    return true;
                }
                if idx < start_idx
                    && !trimmed.is_empty()
                    && !trimmed.starts_with("#[")
                    && !trimmed.starts_with("//")
                    && !trimmed.starts_with("/*")
                    && !trimmed.starts_with('*')
                {
                    break;
                }
            }
            let end_idx = end.line.min(lines.len());
            for line in lines.get(start_idx..end_idx).unwrap_or(&[]) {
                let trimmed = line.trim();
                if is_rust_test_attribute(trimmed) {
                    return true;
                }
                if trimmed.contains("fn ") {
                    break;
                }
            }
            false
        }
        SourceLanguage::Lean => false,
    }
}

fn is_rust_test_attribute(trimmed: &str) -> bool {
    trimmed.starts_with("#[test")
        || trimmed.starts_with("#[rstest")
        || trimmed.starts_with("#[tokio::test")
        || trimmed.contains("::test]")
        || trimmed.contains("::test(")
        || trimmed.contains("::rstest]")
        || trimmed.contains("::rstest(")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[cfg(unix)]
    #[test]
    fn fake_stdio_server_produces_normalized_snapshot_and_shuts_down() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() -> i32 { 42 }\n").unwrap();
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let config = LspServerConfig {
            command: vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                "symbols".into(),
                workspace
                    .path()
                    .join("starts")
                    .to_string_lossy()
                    .into_owned(),
            ],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(30),
            allow_fallback: false,
            environment: vec![("PATH".into(), std::env::var("PATH").unwrap_or_default())],
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        };
        let provider = LspSnapshotProvider::new(config);
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source.clone());
        let identity_before_start = provider.cache_identity(&request);
        let snapshot = crate::source_analysis::provider_contract::assert_provider_contract(
            &provider, &request,
        );
        let identity_after_start = provider.cache_identity(&request);
        assert_ne!(identity_before_start, identity_after_start);
        assert_eq!(snapshot.request_identity, request.cache_identity());
        assert_eq!(snapshot.provider_identity, identity_after_start);
        assert!(!identity_after_start.contains("fake-lsp"));
        assert!(!identity_after_start.contains("fixture-1"));
        assert_eq!(snapshot.backend_kind, SourceBackendKind::Lsp);
        assert_eq!(snapshot.declarations.len(), 1);
        assert_eq!(snapshot.declarations[0].qualified_name, "answer");
        assert_eq!(snapshot.declarations[0].kind, DeclarationKind::Function);
        let rustdoc_json = workspace.path().join("rustdoc.json");
        std::fs::write(&rustdoc_json, "{}").unwrap();
        let mut hybrid_request = SourceAnalysisRequest::new(workspace.path());
        hybrid_request.selected.push(rustdoc_json);
        let hybrid_lsp = provider.analyze(&hybrid_request).unwrap();
        assert_eq!(hybrid_lsp.declarations.len(), 1);
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("starts")).unwrap(),
            "1"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_crash_during_request_returns_error() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let mut config = fake_server_config(workspace.path(), "crash");
        config.request_timeout = Duration::from_secs(1);
        let provider = LspSnapshotProvider::new(config);
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);
        assert!(provider.analyze(&request).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_exit_during_initialize_returns_error_without_timeout() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let provider =
            LspSnapshotProvider::new(fake_server_config(workspace.path(), "initialize-crash"));
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let error = provider.analyze(&request).unwrap_err().to_string();

        assert!(
            error.contains("process closed stdout")
                || error.contains("server exited during initialize"),
            "{error}"
        );
        assert!(error.contains("fixture initialize failure"), "{error}");
        assert!(!error.contains("timed out"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn child_environment_is_allowlisted_and_working_directory_is_workspace() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let mut config = fake_server_config(workspace.path(), "environment-check");
        config.request_timeout = Duration::from_secs(30);
        config
            .command
            .push(workspace.path().to_string_lossy().into_owned());
        config
            .command
            .extend(["LEAN_PATH".into(), "/fixture/lean/lib".into()]);
        config.environment = vec![
            ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
            ("UNTRUSTED_LSP_SECRET".into(), "must-not-leak".into()),
            ("LANG".into(), "C".into()),
        ];
        config.server_environment = vec![("LEAN_PATH".into(), "/fixture/lean/lib".into())];
        let provider = LspSnapshotProvider::new(config);
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();

        assert_eq!(snapshot.declarations.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_publish_diagnostics_are_normalized_into_snapshot() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() -> i32 { 42 }\n").unwrap();
        let provider =
            LspSnapshotProvider::new(fake_server_config(workspace.path(), "diagnostics"));
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source.clone());

        let snapshot = provider.analyze(&request).unwrap();

        assert_eq!(snapshot.diagnostics.len(), 1);
        let diagnostic = &snapshot.diagnostics[0];
        assert_eq!(diagnostic.severity, DiagnosticSeverity::Error);
        assert_eq!(diagnostic.backend, "lsp");
        assert_eq!(diagnostic.message, "fixture diagnostic");
        let span = diagnostic.source.as_ref().unwrap();
        assert_eq!(span.path, source.canonicalize().unwrap().to_string_lossy());
        assert_eq!(span.start.line, 1);
        assert_eq!(span.start.column, 4);
        assert_eq!(span.end.unwrap().column, 6);
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_hover_fills_missing_symbol_documentation() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() -> i32 { 42 }\n").unwrap();
        let provider = LspSnapshotProvider::new(fake_server_config(workspace.path(), "hover"));
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();

        assert_eq!(snapshot.declarations.len(), 1);
        assert_eq!(snapshot.declarations[0].documentation, "Hover **answer**");
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_records_workspace_relative_definition_location() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() -> i32 { 42 }\n").unwrap();
        let provider = LspSnapshotProvider::new(fake_server_config(workspace.path(), "definition"));
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();

        let attributes = &snapshot.declarations[0].attributes;
        assert_eq!(
            attributes.get("lsp:definition_path").map(String::as_str),
            Some("lib.rs")
        );
        assert_eq!(
            attributes
                .get("lsp:definition_start_line")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            attributes
                .get("lsp:definition_start_column")
                .map(String::as_str),
            Some("4")
        );
        assert!(!attributes.contains_key("lsp:definition_uri"));
        assert!(!attributes["lsp:definition_path"].starts_with("file://"));
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn protected_rust_analyzer_live_returns_document_symbols_without_proc() {
        let Ok(server) = std::env::var("SPHINXDOCRS_RUST_ANALYZER") else {
            eprintln!("skipping rust-analyzer live test: SPHINXDOCRS_RUST_ANALYZER is unset");
            return;
        };
        let server = PathBuf::from(server)
            .canonicalize()
            .expect("SPHINXDOCRS_RUST_ANALYZER must name an executable");
        let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is required"));
        let cargo_home = PathBuf::from(
            std::env::var_os("CARGO_HOME").unwrap_or_else(|| home.join(".cargo").into_os_string()),
        );
        let rustup_home = PathBuf::from(
            std::env::var_os("RUSTUP_HOME")
                .unwrap_or_else(|| home.join(".rustup").into_os_string()),
        );
        let toolchain_bin = server
            .parent()
            .expect("rust-analyzer must have a parent directory");
        let toolchain_lib = toolchain_bin
            .parent()
            .expect("rust-analyzer toolchain bin must have a parent directory")
            .join("lib");
        let path = std::env::join_paths([
            cargo_home.join("bin"),
            toolchain_bin.to_path_buf(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("test PATH entries must be valid");
        let workspace = TempDir::new().unwrap();
        let source_root = workspace.path().join("src");
        std::fs::create_dir_all(&source_root).unwrap();
        std::fs::write(
            workspace.path().join("Cargo.toml"),
            "[package]\nname = \"lsp-live-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let source = source_root.join("lib.rs");
        std::fs::write(&source, "pub fn lsp_live_probe() -> u32 { 42 }\n").unwrap();

        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::ProtectedLsp,
            lsp_timeout_ms: 120_000,
            ..Default::default()
        };
        let server_command = vec![
            "/usr/bin/env".into(),
            format!("HOME={}", home.display()),
            format!("PATH={}", path.to_string_lossy()),
            format!("CARGO_HOME={}", cargo_home.display()),
            format!("RUSTUP_HOME={}", rustup_home.display()),
            format!("LD_LIBRARY_PATH={}", toolchain_lib.display()),
            "CARGO_TARGET_DIR=/tmp/rust-analyzer-target".into(),
            server.to_string_lossy().into_owned(),
        ];
        settings.lsp_servers.insert("rust".into(), server_command);
        settings
            .lsp_read_only_roots
            .extend([cargo_home, rustup_home]);
        settings
            .lsp_sandbox_environment
            .insert("LANG".into(), "C".into());
        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, workspace.path())
                .unwrap();
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();

        assert!(
            snapshot
                .declarations
                .iter()
                .any(|declaration| { declaration.qualified_name.ends_with("lsp_live_probe") })
        );
    }

    #[cfg(unix)]
    #[test]
    fn configured_lean_server_live_returns_document_symbols() {
        let Ok(command) = std::env::var("SPHINXDOCRS_LEAN_LSP_COMMAND") else {
            eprintln!(
                "skipping Lean live test: SPHINXDOCRS_LEAN_LSP_COMMAND is unset (expected JSON argv)"
            );
            return;
        };
        let command: Vec<String> = serde_json::from_str(&command)
            .expect("SPHINXDOCRS_LEAN_LSP_COMMAND must be a JSON string array");
        assert!(!command.is_empty(), "Lean LSP argv must not be empty");

        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("Main.lean");
        std::fs::write(&source, "def lspLiveProbe : Nat := 42\n").unwrap();

        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::TrustedLocal,
            lsp_timeout_ms: 120_000,
            ..Default::default()
        };
        settings.lsp_servers.insert("lean".into(), command);
        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Lean, workspace.path())
                .unwrap();
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();

        assert!(
            snapshot
                .declarations
                .iter()
                .any(|declaration| { declaration.qualified_name.ends_with("lspLiveProbe") })
        );
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn protected_lean_server_live_returns_document_symbols_without_proc() {
        let Ok(command) = std::env::var("SPHINXDOCRS_LEAN_LSP_COMMAND") else {
            eprintln!(
                "skipping protected Lean live test: SPHINXDOCRS_LEAN_LSP_COMMAND is unset"
            );
            return;
        };
        let command: Vec<String> = serde_json::from_str(&command)
            .expect("SPHINXDOCRS_LEAN_LSP_COMMAND must be a JSON string array");
        assert!(!command.is_empty(), "Lean LSP argv must not be empty");
        let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is required"));
        let elan_home = PathBuf::from(
            std::env::var_os("ELAN_HOME").unwrap_or_else(|| home.join(".elan").into_os_string()),
        );
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("Main.lean");
        std::fs::write(&source, "def lspProtectedLeanProbe : Nat := 42\n").unwrap();

        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::ProtectedLsp,
            lsp_timeout_ms: 120_000,
            ..Default::default()
        };
        settings.lsp_servers.insert("lean".into(), command);
        settings.lsp_read_only_roots.push(elan_home.clone());
        settings
            .lsp_server_environment
            .entry("lean".into())
            .or_default()
            .insert("ELAN_HOME".into(), elan_home.to_string_lossy().into_owned());
        settings
            .lsp_sandbox_environment
            .insert("LANG".into(), "C".into());
        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Lean, workspace.path())
                .unwrap();
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|declaration| declaration.qualified_name.ends_with("lspProtectedLeanProbe"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn lean_file_progress_waits_for_elaboration_preserves_diagnostics_and_times_out() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("Demo.lean");
        std::fs::write(&source, "theorem add_zero (n : Nat) : n + 0 = n := by sorry\n").unwrap();
        std::fs::write(workspace.path().join("lean-toolchain"), "leanprover/lean4:v4.16.0\n")
            .unwrap();

        let mut config = fake_server_config(workspace.path(), "lean-progress");
        config.language = SourceLanguage::Lean;
        let provider = LspSnapshotProvider::new(config.clone());
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source.clone());

        let snapshot = provider.analyze(&request).unwrap();
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|d| d.qualified_name == "Demo.add_zero")
        );
        assert!(
            snapshot
                .diagnostics
                .iter()
                .any(|d| d.message.contains("sorry"))
        );
        let id_v1 = provider.cache_identity(&request);
        std::fs::write(workspace.path().join("lean-toolchain"), "leanprover/lean4:v4.17.0\n")
            .unwrap();
        assert_ne!(id_v1, provider.cache_identity(&request));

        let mut timeout_config = fake_server_config(workspace.path(), "lean-progress-timeout");
        timeout_config.language = SourceLanguage::Lean;
        timeout_config.request_timeout = Duration::from_millis(200);
        let timeout_provider = LspSnapshotProvider::new(timeout_config);
        let err = timeout_provider.analyze(&request).unwrap_err();
        let error_message = err.to_string();
        assert!(error_message.contains("fileProgress") | error_message.contains("timed out"));

        // Verify DocumentReadinessProtocol branch selection & notification parsing.
        let immediate = DocumentReadinessProtocol::from_initialize(
            SourceLanguage::Rust,
            &json!({"serverInfo": {"name": "rust-analyzer"}}),
        );
        assert_eq!(immediate, DocumentReadinessProtocol::Immediate);
        let lean_proto = DocumentReadinessProtocol::from_initialize(
            SourceLanguage::Lean,
            &json!({"serverInfo": {"name": "Lean 4"}}),
        );
        assert_eq!(
            lean_proto,
            DocumentReadinessProtocol::NotificationProgress {
                method: "$/lean/fileProgress",
                initial_probe: Duration::from_millis(150),
            }
        );
        let other_uri_msg = RpcMessage {
            id: None,
            method: Some("$/lean/fileProgress".into()),
            result: None,
            error: None,
            params: Some(json!({"textDocument": {"uri": "file:///other.lean"}, "processing": [{"kind": 1}]})),
        };
        assert_eq!(
            lean_proto.notification_processing_state(&other_uri_msg, "file:///Demo.lean"),
            None
        );
        assert_eq!(
            immediate.notification_processing_state(&other_uri_msg, "file:///other.lean"),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn lean_rpc_probe_decodes_semantics_and_handles_unsupported_servers() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("Demo.lean");
        std::fs::write(&source, "theorem Demo.add_zero : True := trivial\n").unwrap();

        let mut rpc_cfg = fake_server_config(workspace.path(), "lean-rpc");
        rpc_cfg.language = SourceLanguage::Lean;
        let rpc_provider = LspSnapshotProvider::new(rpc_cfg);
        let probed = rpc_provider
            .probe_lean_rpc(&source, &["Demo.add_zero".into()])
            .unwrap()
            .unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].decl_name, "Demo.add_zero");
        assert!(!probed[0].has_sorry);
        assert_eq!(probed[0].used_constants, vec!["Demo.base"]);

        let mut unsupported_cfg = fake_server_config(workspace.path(), "lean-rpc-unsupported");
        unsupported_cfg.language = SourceLanguage::Lean;
        let unsupported_provider = LspSnapshotProvider::new(unsupported_cfg);
        assert_eq!(
            unsupported_provider
                .probe_lean_rpc(&source, &["Demo.add_zero".into()])
                .unwrap(),
            None
        );

        let rust_provider = LspSnapshotProvider::new(fake_server_config(workspace.path(), "symbols"));
        assert!(rust_provider.probe_lean_rpc(&source, &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn fake_server_timeout_terminates_child() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let mut config = fake_server_config(workspace.path(), "timeout");
        config.request_timeout = Duration::from_millis(75);
        let provider = LspSnapshotProvider::new(config);
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);
        let error = provider.analyze(&request).unwrap_err();
        assert!(error.to_string().contains("timed out"));
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_descendants_in_the_server_process_group() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        let marker = workspace.path().join("descendant-survived");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let config = LspServerConfig {
            command: vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                "descendant-timeout".into(),
                marker.to_string_lossy().into_owned(),
            ],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_millis(100),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        };
        let provider = LspSnapshotProvider::new(config);
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);
        assert!(
            provider
                .analyze(&request)
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        thread::sleep(Duration::from_millis(700));
        assert!(
            !marker.exists(),
            "server descendant survived timeout cleanup"
        );
    }

    #[cfg(unix)]
    fn fake_server_config(workspace: &Path, behavior: &str) -> LspServerConfig {
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        LspServerConfig {
            command: vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                behavior.into(),
            ],
            workspace_root: workspace.to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(30),
            allow_fallback: false,
            environment: vec![("PATH".into(), std::env::var("PATH").unwrap_or_default())],
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        }
    }

    #[test]
    fn frame_reader_rejects_oversized_incomplete_and_duplicate_headers() {
        let mut oversized = &b"Content-Length: 999\r\n\r\nx"[..];
        assert!(read_frame(&mut oversized, 8).is_err());
        let mut missing = &b"X: y\r\n\r\nx"[..];
        assert!(read_frame(&mut missing, 8).is_err());
        let mut bad_length = &b"Content-Length: nope\r\n\r\nx"[..];
        assert!(read_frame(&mut bad_length, 8).is_err());
        let duplicate = &b"Content-Length: 1\r\nContent-Length: 1\r\n\r\nx"[..];
        assert!(read_frame(&mut &duplicate[..], 8).is_err());
        let unterminated = vec![b'a'; MAX_HEADER_BYTES + 1024];
        assert!(read_frame(&mut &unterminated[..], 8).is_err());
        let incomplete = &b"Content-Length: 1\r\n"[..];
        assert!(read_frame(&mut &incomplete[..], 8).is_err());
        let body = vec![b'x'; MAX_MESSAGE_BYTES + 1];
        let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        framed.extend_from_slice(&body);
        assert!(read_frame(&mut &framed[..], usize::MAX).is_err());
    }

    #[test]
    fn lsp_server_settings_reject_unbounded_timeouts() {
        let mut settings = SourceDocsSettings::default();
        settings
            .lsp_servers
            .insert("rust".into(), vec!["rust-analyzer".into()]);
        settings.lsp_timeout_ms = MAX_REQUEST_TIMEOUT_MS + 1;
        let error = LspServerConfig::from_settings(
            &settings,
            SourceLanguage::Rust,
            Path::new("/workspace"),
        )
        .unwrap_err();
        assert!(error.to_string().contains("timeout must be between"));
    }

    #[test]
    fn hover_documentation_normalizes_supported_content_and_rejects_oversized_text() {
        assert_eq!(
            hover_documentation(&json!({
                "contents": {"kind": "markdown", "value": " **docs**\n"}
            }))
            .as_deref(),
            Some("**docs**")
        );
        assert_eq!(
            hover_documentation(&json!({
                "contents": ["summary", {"language": "rust", "value": "fn answer()"}]
            }))
            .as_deref(),
            Some("summary\n\nfn answer()")
        );
        assert!(hover_documentation(&json!({"contents": null})).is_none());
        let oversized = "x".repeat(MAX_HOVER_CONTENT_BYTES + 1);
        assert!(hover_documentation(&json!({"contents": oversized})).is_none());
    }

    #[test]
    fn rpc_reader_rejects_malformed_json_and_non_jsonrpc_messages() {
        assert!(parse_rpc_message(b"not json").is_err());
        assert!(parse_rpc_message(br#"{"method":"textDocument/publishDiagnostics"}"#).is_err());
        assert!(parse_rpc_message(br#"{"jsonrpc":"2.0","id":1,"result":null}"#).is_ok());
    }

    #[test]
    fn utf16_positions_convert_to_utf8_byte_columns() {
        let text = "a\u{1f600}b\nnext";
        let (start, end) = positions_from_range(
            &json!({"start":{"line":0,"character":3},"end":{"line":1,"character":4}}),
            text,
        )
        .unwrap();
        assert_eq!(start.column, 5);
        assert_eq!(end.line, 2);
        assert_eq!(end.column, 4);
    }

    #[test]
    fn document_symbols_map_nested_names_and_kinds() {
        assert_eq!(lsp_kind(5), Some(DeclarationKind::Class));
        assert_eq!(lsp_kind(12), Some(DeclarationKind::Function));
        assert_eq!(lsp_kind(999), None);
    }

    #[test]
    fn executable_resolution_reports_missing_command_without_shell_fallback() {
        let error = resolve_executable("sphinxdocrs-command-that-does-not-exist", Path::new("."))
            .unwrap_err();
        assert!(error.to_string().contains("configured executable"));
    }

    #[test]
    fn file_uri_round_trips_reserved_path_characters() {
        let workspace = TempDir::new().unwrap();
        let path = workspace.path().join("space # percent% unicode-é.rs");
        std::fs::write(&path, "").unwrap();
        let uri = file_uri(&path).unwrap();
        assert!(uri.contains("%20"));
        assert!(uri.contains("%23"));
        assert!(uri.contains("%25"));
        assert_eq!(
            local_path_from_file_uri(&uri).unwrap(),
            path.canonicalize().unwrap()
        );
    }

    #[test]
    fn diagnostic_file_uri_must_resolve_inside_workspace() {
        let workspace = TempDir::new().unwrap();
        let inside = workspace.path().join("inside.rs");
        std::fs::write(&inside, "").unwrap();
        let outside = TempDir::new().unwrap();
        let external = outside.path().join("external.rs");
        std::fs::write(&external, "").unwrap();
        assert!(diagnostic_path_from_uri(&file_uri(&inside).unwrap(), workspace.path()).is_some());
        assert!(
            diagnostic_path_from_uri(&file_uri(&external).unwrap(), workspace.path()).is_none()
        );
        assert!(local_path_from_file_uri("file:///tmp/bad%Q0path").is_none());
    }

    #[test]
    fn definition_locations_accept_links_but_reject_external_targets() {
        let workspace = TempDir::new().unwrap();
        let inside = workspace.path().join("inside.rs");
        std::fs::write(&inside, "pub fn answer() {}\n").unwrap();
        let outside = TempDir::new().unwrap();
        let external = outside.path().join("external.rs");
        std::fs::write(&external, "pub fn outside() {}\n").unwrap();
        let location = json!({
            "uri": file_uri(&inside).unwrap(),
            "range": {
                "start": {"line": 0, "character": 4},
                "end": {"line": 0, "character": 6}
            }
        });
        let location_link = json!({
            "targetUri": file_uri(&inside).unwrap(),
            "targetRange": {
                "start": {"line": 0, "character": 0},
                "end": {"line": 0, "character": 19}
            },
            "targetSelectionRange": {
                "start": {"line": 0, "character": 4},
                "end": {"line": 0, "character": 6}
            }
        });

        let span = definition_span_from_response(
            &json!([
                {
                    "uri": file_uri(&external).unwrap(),
                    "range": {
                        "start": {"line": 0, "character": 0},
                        "end": {"line": 0, "character": 6}
                    }
                },
                location,
            ]),
            workspace.path(),
        )
        .unwrap();
        assert_eq!(span.path, "inside.rs");
        assert_eq!(span.start.column, 4);
        assert_eq!(span.end.unwrap().column, 6);
        assert!(definition_span_from_response(&location_link, workspace.path()).is_some());
        assert!(
            definition_span_from_response(
                &json!({"uri": file_uri(&external).unwrap(), "range": {}}),
                workspace.path()
            )
            .is_none()
        );
    }

    #[test]
    fn provider_identity_hashes_secret_arguments_without_exposing_them() {
        let root = TempDir::new().unwrap();
        let request = SourceAnalysisRequest::new(root.path());
        let mut config = fake_server_config(root.path(), "normal");
        config.command.push("token=do-not-print".into());
        let provider = LspSnapshotProvider::new(config);
        let identity = provider.cache_identity(&request);
        assert!(identity.starts_with("lsp:"));
        assert!(!identity.contains("do-not-print"));
    }

    #[test]
    fn initialize_server_info_is_optional_bounded_and_hashed() {
        let reported = initialize_server_identity(&json!({
            "serverInfo": {"name": "rust-analyzer", "version": "2026-10-04"}
        }));
        let changed_version = initialize_server_identity(&json!({
            "serverInfo": {"name": "rust-analyzer", "version": "next"}
        }));

        assert!(reported.starts_with("reported-"));
        assert!(!reported.contains("rust-analyzer"));
        assert!(!reported.contains("2026-10-04"));
        assert_ne!(reported, changed_version);
        assert_eq!(initialize_server_identity(&json!({})), "unreported");
        assert_eq!(
            initialize_server_identity(&json!({"serverInfo":{"name":""}})),
            "unreported"
        );
        let long_name = "x".repeat(MAX_SERVER_INFO_FIELD_BYTES + 1);
        assert_eq!(
            initialize_server_identity(&json!({"serverInfo":{"name":long_name}})),
            "unreported"
        );
    }

    #[test]
    fn capability_identities_change_with_client_profile_and_server_flags() {
        let workspace = TempDir::new().unwrap();
        let request = SourceAnalysisRequest::new(workspace.path());
        let provider = LspSnapshotProvider::new(fake_server_config(workspace.path(), "normal"));
        assert_ne!(
            provider.configuration_identity_for_profile(&request, "profile-a"),
            provider.configuration_identity_for_profile(&request, "profile-b")
        );
        let document_symbols = initialize_capability_identity(&json!({
            "capabilities": {"documentSymbolProvider": true}
        }));
        let with_hover = initialize_capability_identity(&json!({
            "capabilities": {"documentSymbolProvider": true, "hoverProvider": true}
        }));
        assert!(document_symbols.starts_with("reported-"));
        assert_ne!(document_symbols, with_hover);
        assert_eq!(initialize_capability_identity(&json!({})), "unreported");
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn mxc_provider_prepares_read_only_networkless_no_proc_lsp_request() {
        let workspace = TempDir::new().unwrap();
        let toolchain = TempDir::new().unwrap();
        let config = LspServerConfig {
            command: vec!["/usr/bin/cat".into()],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(1),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: vec![("LEAN_PATH".into(), "/opt/lean/lib".into())],
            max_message_bytes: 1024 * 1024,
        };
        let request = MxcSandboxProvider::prepare_lsp(
            &config,
            Path::new("/usr/bin/cat"),
            &[toolchain.path().to_path_buf()],
            &[
                ("LANG".into(), "C".into()),
                ("LEAN_PATH".into(), "/shared/lean/lib".into()),
            ],
            &super::super::config::MxcLspConfig::default(),
        )
        .unwrap();
        let workspace = workspace
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let toolchain = toolchain
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();

        assert_eq!(request.containment, mxc_sdk::v1::Containment::Process);
        let filesystem = request.filesystem.as_ref().unwrap();
        assert_eq!(
            mxc_procfs_policy(&super::super::config::MxcLspConfig::default()),
            mxc_sdk::v1::ProcfsPolicy::Omit
        );
        assert_eq!(
            mxc_procfs_policy(&super::super::config::MxcLspConfig {
                mount_procfs: true,
                ..Default::default()
            }),
            mxc_sdk::v1::ProcfsPolicy::Mount
        );
        assert!(filesystem.readonly_paths.contains(&workspace));
        assert!(filesystem.readonly_paths.contains(&toolchain));
        assert!(filesystem.readwrite_paths.is_empty());
        assert_eq!(
            request
                .network
                .as_ref()
                .and_then(|network| network.egress.as_ref())
                .and_then(|egress| egress.default),
            Some(mxc_sdk::v1::NetworkAction::Deny)
        );
        let environment = request.environment.as_ref().unwrap();
        assert!(environment.contains(&("LANG".into(), "C".into())));
        assert!(environment.contains(&("LEAN_PATH".into(), "/opt/lean/lib".into())));
        assert_eq!(request.inherit_default_environment, Some(false));
        assert!(request.command.contains("/usr/bin/cat"));
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn ai_sandbox_provider_maps_the_same_mxc_json_policy() {
        let workspace = TempDir::new().unwrap();
        let toolchain = TempDir::new().unwrap();
        let config = LspServerConfig {
            command: vec!["/usr/bin/python3".into(), "-c".into(), "print('ok')".into()],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(1),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: vec![("LANG".into(), "C".into())],
            max_message_bytes: 1024 * 1024,
        };
        let settings = super::super::config::MxcLspConfig {
            timeout_ms: 12_000,
            ..Default::default()
        };
        let request = AiSandboxProvider::prepare_lsp(
            &config,
            Path::new("/usr/bin/python3"),
            &[toolchain.path().to_path_buf()],
            &[("LANG".into(), "C".into())],
            &settings,
        )
        .unwrap();

        assert_eq!(request.sandbox, ai_sandbox::SandboxType::LinuxSeccomp);
        assert_eq!(
            request.network_policy,
            ai_sandbox::NetworkSandboxPolicy::NoAccess
        );
        assert_eq!(
            std::mem::discriminant(&request.file_system_policy),
            std::mem::discriminant(
                &ai_sandbox::FileSystemSandboxPolicy::ReadOnlyWithRoots {
                    read_only_roots: Vec::new(),
                }
            )
        );
        assert!(
            !request
                .command
                .windows(2)
                .any(|pair| pair == ["--proc", "/proc"])
        );
        assert!(
            request
                .command
                .iter()
                .any(|argument| argument == "print('ok')")
        );
        assert!(
            request
                .command
                .iter()
                .any(|argument| argument == "/usr/bin/python3")
        );
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn protected_lsp_fake_server_runs_under_mxc_no_proc_policy() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::ProtectedLsp,
            lsp_timeout_ms: 30_000,
            ..Default::default()
        };
        settings.lsp_servers.insert(
            "rust".into(),
            vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                "symbols".into(),
            ],
        );
        settings
            .lsp_read_only_roots
            .push(PathBuf::from("/usr/local"));
        settings
            .lsp_read_only_roots
            .push(fake_server.parent().unwrap().to_path_buf());
        settings
            .lsp_sandbox_environment
            .insert("LANG".into(), "C".into());
        settings
            .lsp_sandbox_environment
            .insert("PATH".into(), "/usr/local/bin:/usr/bin:/bin".into());
        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, workspace.path())
                .unwrap();
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();
        assert_eq!(snapshot.declarations.len(), 1);
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn protected_lsp_fake_server_runs_under_ai_sandbox_mxc_policy() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::ProtectedLsp,
            lsp_sandbox_engine: SourceSandboxEngine::AiSandbox,
            lsp_timeout_ms: 30_000,
            ..Default::default()
        };
        settings.lsp_servers.insert(
            "rust".into(),
            vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                "symbols".into(),
            ],
        );
        settings
            .lsp_read_only_roots
            .push(PathBuf::from("/usr/local"));
        settings
            .lsp_read_only_roots
            .push(fake_server.parent().unwrap().to_path_buf());
        settings
            .lsp_sandbox_environment
            .insert("LANG".into(), "C".into());
        settings
            .lsp_sandbox_environment
            .insert("PATH".into(), "/usr/local/bin:/usr/bin:/bin".into());
        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, workspace.path())
                .unwrap();
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let snapshot = provider.analyze(&request).unwrap();
        assert_eq!(snapshot.declarations.len(), 1);
    }

    #[cfg(all(feature = "source-sandbox", target_os = "linux"))]
    #[test]
    fn protected_lsp_settings_select_explicit_root_policy_without_starting() {
        let workspace = TempDir::new().unwrap();
        let toolchain = workspace.path().join("toolchain");
        let rust_toolchain = workspace.path().join("rust-toolchain");
        let lean_toolchain = workspace.path().join("lean-toolchain");
        std::fs::create_dir_all(&toolchain).unwrap();
        std::fs::create_dir_all(&rust_toolchain).unwrap();
        std::fs::create_dir_all(&lean_toolchain).unwrap();
        let mut settings = SourceDocsSettings {
            backend: super::super::provider::SourceBackendMode::Lsp,
            lsp_sandbox: SourceSandboxMode::ProtectedLsp,
            ..Default::default()
        };
        settings
            .lsp_servers
            .insert("rust".into(), vec!["rust-analyzer".into()]);
        settings.lsp_read_only_roots.push(toolchain.clone());
        settings
            .lsp_server_read_only_roots
            .insert("rust".into(), vec![rust_toolchain.clone()]);
        settings
            .lsp_server_read_only_roots
            .insert("lean".into(), vec![lean_toolchain]);
        settings
            .lsp_server_environment
            .entry("rust".into())
            .or_default()
            .insert("RUSTUP_HOME".into(), "/opt/rustup".into());

        let provider =
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, workspace.path())
                .unwrap();

        assert_eq!(
            provider.execution,
            LspExecutionMode::ProtectedLsp {
                engine: SourceSandboxEngine::Mxc,
                read_only_roots: vec![rust_toolchain, toolchain],
                environment: Vec::new(),
                mxc_config: super::super::config::MxcLspConfig::default(),
            }
        );
        assert_eq!(
            provider.config.server_environment,
            [("RUSTUP_HOME".into(), "/opt/rustup".into())]
        );
        assert!(provider.process.lock().unwrap().is_none());

        let mut missing_roots = settings;
        missing_roots.lsp_read_only_roots.clear();
        missing_roots.lsp_server_read_only_roots.remove("rust");
        let error = match LspSnapshotProvider::from_settings(
            &missing_roots,
            SourceLanguage::Rust,
            workspace.path(),
        ) {
            Ok(_) => panic!("protected provider accepted an empty toolchain root list"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("explicit read-only toolchain roots")
        );
    }

    #[cfg(unix)]
    #[test]
    fn path_outside_workspace_is_rejected_before_server_start() {
        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let source = outside.path().join("outside.rs");
        std::fs::write(&source, "pub fn outside() {}\n").unwrap();
        let counter = workspace.path().join("starts");
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let provider = LspSnapshotProvider::new(LspServerConfig {
            command: vec![
                "python3".into(),
                fake.to_string_lossy().into_owned(),
                "symbols".into(),
                counter.to_string_lossy().into_owned(),
            ],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(1),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        });
        let mut request = SourceAnalysisRequest::new(outside.path());
        request.selected.push(source);
        let error = provider.analyze(&request).unwrap_err();
        assert!(error.to_string().contains("outside workspace root"));
        assert!(!counter.exists());
    }

    #[cfg(unix)]
    #[test]
    fn replaced_selected_path_cannot_escape_workspace_before_server_start() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let source = workspace.path().join("lib.rs");
        let outside_source = outside.path().join("outside.rs");
        std::fs::write(&source, "pub fn original() {}\n").unwrap();
        std::fs::write(&outside_source, "pub fn outside() {}\n").unwrap();
        std::fs::remove_file(&source).unwrap();
        symlink(&outside_source, &source).unwrap();

        let counter = workspace.path().join("starts");
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let provider = LspSnapshotProvider::new(LspServerConfig {
            command: vec![
                "python3".into(),
                fake.to_string_lossy().into_owned(),
                "symbols".into(),
                counter.to_string_lossy().into_owned(),
            ],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(1),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        });
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);

        let error = provider.analyze(&request).unwrap_err();
        assert!(error.to_string().contains("outside workspace root"));
        assert!(
            !counter.exists(),
            "LSP server started for replaced source path"
        );
    }

    #[cfg(unix)]
    #[test]
    fn oversized_source_is_rejected_before_server_start() {
        let workspace = TempDir::new().unwrap();
        let source = workspace.path().join("large.rs");
        std::fs::write(&source, vec![b'x'; MAX_SOURCE_DOCUMENT_BYTES + 1]).unwrap();
        let counter = workspace.path().join("starts");
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let provider = LspSnapshotProvider::new(LspServerConfig {
            command: vec![
                "python3".into(),
                fake.to_string_lossy().into_owned(),
                "symbols".into(),
                counter.to_string_lossy().into_owned(),
            ],
            workspace_root: workspace.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::from_secs(1),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        });
        let mut request = SourceAnalysisRequest::new(workspace.path());
        request.selected.push(source);
        let error = provider.analyze(&request).unwrap_err();
        assert!(error.to_string().contains("document limit"));
        assert!(!counter.exists());
    }

    #[cfg(unix)]
    #[test]
    fn source_discovery_allows_internal_symlinks_and_skips_external_cycles() {
        use std::os::unix::fs::symlink;

        let workspace = TempDir::new().unwrap();
        let source_dir = workspace.path().join("src");
        let real_dir = source_dir.join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let source = real_dir.join("lib.rs");
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();
        symlink(&real_dir, source_dir.join("alias")).unwrap();
        symlink(workspace.path(), source_dir.join("back-to-root")).unwrap();
        let outside = TempDir::new().unwrap();
        let external_dir = outside.path().join("external");
        std::fs::create_dir(&external_dir).unwrap();
        std::fs::write(external_dir.join("outside.rs"), "pub fn outside() {}\n").unwrap();
        symlink(&external_dir, source_dir.join("external")).unwrap();
        let provider = LspSnapshotProvider::new(fake_server_config(workspace.path(), "symbols"));
        let request = SourceAnalysisRequest::new(workspace.path());
        let paths = provider.source_paths(&request).unwrap();
        assert_eq!(paths, [source.canonicalize().unwrap()]);
    }

    #[test]
    fn python_source_discovery_and_test_classification_work() {
        let workspace = TempDir::new().unwrap();
        let pkg = workspace.path().join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        let py_file = pkg.join("test_demo.py");
        std::fs::write(
            &py_file,
            "def test_alpha():\n    pass\n\ndef helper():\n    pass\n",
        )
        .unwrap();
        let mut config = fake_server_config(workspace.path(), "symbols");
        config.language = SourceLanguage::Python;
        let provider = LspSnapshotProvider::new(config);
        let request = SourceAnalysisRequest::new(workspace.path());
        let paths = provider.source_paths(&request).unwrap();
        assert_eq!(paths, [py_file.canonicalize().unwrap()]);

        let pos = SourcePosition {
            byte: 0,
            line: 1,
            column: 0,
        };
        let fn_item = json!({"kind": 12});
        assert!(symbol_is_test_function(
            &fn_item,
            "test_alpha",
            None,
            "def test_alpha():\n    pass\n",
            pos,
            pos,
            SourceLanguage::Python,
        ));
        assert!(!symbol_is_test_function(
            &fn_item,
            "helper",
            None,
            "def helper():\n    pass\n",
            pos,
            pos,
            SourceLanguage::Python,
        ));
    }

    #[test]
    fn rust_test_classification_recognizes_test_and_rstest_attributes() {
        let rust_source = "#[rstest]\n#[case(1)]\nfn check_case(#[case] x: i32) {\n    assert_eq!(x, 1);\n}\n\npub fn api_fn() {}\n";
        let fn_item = json!({"kind": 12});
        let test_start = SourcePosition {
            byte: 21,
            line: 3,
            column: 0,
        };
        let test_end = SourcePosition {
            byte: 75,
            line: 5,
            column: 1,
        };
        assert!(symbol_is_test_function(
            &fn_item,
            "check_case",
            None,
            rust_source,
            test_start,
            test_end,
            SourceLanguage::Rust,
        ));
        let api_start = SourcePosition {
            byte: 77,
            line: 7,
            column: 0,
        };
        assert!(!symbol_is_test_function(
            &fn_item,
            "api_fn",
            None,
            rust_source,
            api_start,
            api_start,
            SourceLanguage::Rust,
        ));
    }

    #[test]
    fn readiness_protocol_and_lean_rpc_probe_cover_edge_cases() {
        let lean_init = json!({"serverInfo": {"name": "Lean 4 Language Server"}});
        let rust_init = json!({"serverInfo": {"name": "rust-analyzer"}});
        let lean_proto = DocumentReadinessProtocol::from_initialize(SourceLanguage::Lean, &lean_init);
        assert_eq!(
            lean_proto,
            DocumentReadinessProtocol::NotificationProgress {
                method: "$/lean/fileProgress",
                initial_probe: Duration::from_millis(150),
            }
        );
        let imm_proto = DocumentReadinessProtocol::from_initialize(SourceLanguage::Rust, &lean_init);
        assert_eq!(imm_proto, DocumentReadinessProtocol::Immediate);
        assert_eq!(
            DocumentReadinessProtocol::from_initialize(SourceLanguage::Lean, &rust_init),
            DocumentReadinessProtocol::Immediate
        );

        let msg_active = RpcMessage {
            id: None,
            method: Some("$/lean/fileProgress".into()),
            params: Some(json!({
                "textDocument": {"uri": "file:///a.lean"},
                "processing": [{"range": {}}]
            })),
            result: None,
            error: None,
        };
        let msg_done = RpcMessage {
            id: None,
            method: Some("$/lean/fileProgress".into()),
            params: Some(json!({
                "textDocument": {"uri": "file:///a.lean"},
                "processing": []
            })),
            result: None,
            error: None,
        };
        let msg_other_uri = RpcMessage {
            id: None,
            method: Some("$/lean/fileProgress".into()),
            params: Some(json!({
                "textDocument": {"uri": "file:///other.lean"},
                "processing": []
            })),
            result: None,
            error: None,
        };
        let msg_other_method = RpcMessage {
            id: None,
            method: Some("textDocument/publishDiagnostics".into()),
            params: None,
            result: None,
            error: None,
        };
        assert_eq!(
            imm_proto.notification_processing_state(&msg_active, "file:///a.lean"),
            None
        );
        assert_eq!(
            lean_proto.notification_processing_state(&msg_other_method, "file:///a.lean"),
            None
        );
        assert_eq!(
            lean_proto.notification_processing_state(&msg_other_uri, "file:///a.lean"),
            None
        );
        assert_eq!(
            lean_proto.notification_processing_state(&msg_active, "file:///a.lean"),
            Some(true)
        );
        assert_eq!(
            lean_proto.notification_processing_state(&msg_done, "file:///a.lean"),
            Some(false)
        );

        let workspace = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let lean_file = workspace.path().join("Demo.lean");
        let outside_file = outside.path().join("Out.lean");
        std::fs::write(&lean_file, "def x : Nat := 1\n").unwrap();
        std::fs::write(&outside_file, "def y : Nat := 2\n").unwrap();

        let mut cfg = fake_server_config(workspace.path(), "lean-rpc-unsupported");
        cfg.language = SourceLanguage::Lean;
        let provider_unsup = LspSnapshotProvider::new(cfg);
        assert!(
            provider_unsup
                .probe_lean_rpc(&outside_file, &["Demo.x".into()])
                .is_err()
        );
        assert_eq!(
            provider_unsup
                .probe_lean_rpc(&lean_file, &["Demo.x".into()])
                .unwrap(),
            None
        );

        let mut cfg_null = fake_server_config(workspace.path(), "symbols");
        cfg_null.language = SourceLanguage::Lean;
        let provider_null = LspSnapshotProvider::new(cfg_null);
        assert_eq!(
            provider_null
                .probe_lean_rpc(&lean_file, &["Demo.x".into()])
                .unwrap(),
            None
        );
    }
}

#[test]
fn outgoing_rpc_messages_obey_the_frame_limit() {
    let message = json!({"jsonrpc":"2.0", "method":"test", "params":"x".repeat(100)});
    let mut output = Vec::new();
    assert!(write_frame(&mut output, &message, 32).is_err());
    assert!(output.is_empty());
}

#[cfg(test)]
mod extra_coverage_tests {
    use super::*;
    use crate::source_docs::SourceBackendMode;
    use std::io::Cursor;
    use tempfile::TempDir;

    #[test]
    fn settings_and_client_reject_relative_roots_nul_args_and_invalid_timeouts() {
        let mut settings = SourceDocsSettings {
            backend: SourceBackendMode::Lsp,
            ..Default::default()
        };
        settings
            .lsp_servers
            .insert("rust".into(), vec!["rust-analyzer".into()]);

        // Relative workspace_root fails.
        assert!(
            LspSnapshotProvider::from_settings(
                &settings,
                SourceLanguage::Rust,
                Path::new("relative/root"),
            )
            .is_err()
        );

        let abs = TempDir::new().unwrap();
        // Timeout 0 fails.
        settings.lsp_timeout_ms = 0;
        assert!(
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, abs.path()).is_err()
        );
        // Timeout > MAX fails.
        settings.lsp_timeout_ms = MAX_REQUEST_TIMEOUT_MS + 1;
        assert!(
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, abs.path()).is_err()
        );
        settings.lsp_timeout_ms = 1_000;

        // Command with NUL byte fails.
        settings
            .lsp_servers
            .insert("rust".into(), vec!["bad\0cmd".into()]);
        assert!(
            LspSnapshotProvider::from_settings(&settings, SourceLanguage::Rust, abs.path()).is_err()
        );

        // LspProcess::start rejects zero and over-max request_timeout.
        let zero_cfg = LspServerConfig {
            command: vec!["true".into()],
            workspace_root: abs.path().to_path_buf(),
            language: SourceLanguage::Rust,
            request_timeout: Duration::ZERO,
            allow_fallback: false,
            environment: vec![],
            server_environment: vec![],
            max_message_bytes: 1024,
        };
        assert!(LspProcess::start(zero_cfg.clone(), LspExecutionMode::TrustedLocal).is_err());
        let huge_cfg = LspServerConfig {
            request_timeout: Duration::from_millis(MAX_REQUEST_TIMEOUT_MS + 1),
            ..zero_cfg
        };
        assert!(LspProcess::start(huge_cfg, LspExecutionMode::TrustedLocal).is_err());

        // Relative path with `/` fails executable resolution.
        assert!(resolve_executable("./nonexistent_lsp_bin", abs.path()).is_err());
    }

    #[test]
    fn frame_reader_hover_and_test_classifiers_cover_edge_cases() {
        // LF-only header lines in read_frame.
        let lf_frame = b"Content-Length: 2\n\n{}";
        let body = read_frame(&mut Cursor::new(&lf_frame[..]), 1024)
            .unwrap()
            .unwrap();
        assert_eq!(body, b"{}");

        // Hover normalization with object `{ "value": "..." }` and oversized hover text.
        assert_eq!(
            hover_documentation(&json!({"contents": {"value": "doc text"}})).as_deref(),
            Some("doc text")
        );
        let huge = "a".repeat(MAX_HOVER_CONTENT_BYTES + 1);
        assert!(hover_documentation(&json!({"contents": huge})).is_none());

        // Rust test attribute variants and Python `test` inside Test* class.
        for attr in [
            "#[test]",
            "#[tokio::test]",
            "#[pkg::test]",
            "#[pkg::test(flavor = \"multi_thread\")]",
            "#[pkg::rstest]",
        ] {
            assert!(is_rust_test_attribute(attr), "{attr}");
        }
        let pos = SourcePosition {
            byte: 0,
            line: 1,
            column: 0,
        };
        assert!(symbol_is_test_function(
            &json!({"name": "any", "isTest": true}),
            "any",
            None,
            "",
            pos,
            pos,
            SourceLanguage::Python,
        ));
        assert!(symbol_is_test_function(
            &json!({"name": "test", "kind": 6}),
            "test",
            Some("TestWidget"),
            "",
            pos,
            pos,
            SourceLanguage::Python,
        ));
    }

    #[test]
    fn collect_source_files_handles_relative_roots_file_roots_and_empty_dirs() {
        let dir = TempDir::new().unwrap();
        assert!(collect_source_files(Path::new("relative_nonexistent"), SourceLanguage::Rust).is_err());

        let file = dir.path().join("single.rs");
        std::fs::write(&file, "pub fn one() {}\n").unwrap();
        // When passed a regular file instead of a directory, read_dir returns Io error.
        assert!(collect_source_files(&file, SourceLanguage::Rust).is_err());

        // `target` directory at root is skipped for Rust discovery.
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("target/gen.rs"), "pub fn gen() {}\n").unwrap();
        let found = collect_source_files(dir.path(), SourceLanguage::Rust).unwrap();
        assert!(!found.iter().any(|p| p.ends_with("gen.rs")));
        assert!(found.iter().any(|p| p.ends_with("single.rs")));
    }
}
