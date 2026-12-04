use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum YTrayError {
    #[error("浏览器启动失败：{0}")]
    LaunchFailed(String),
    #[error("不允许覆盖实例隔离或调试参数：{0}")]
    InvalidFlag(String),
    #[error("启动地址无效：{0}")]
    InvalidURL(String),
    #[error("浏览器可执行文件不可用：{0}")]
    InvalidExecutable(String),
    #[error("调试端口 {0} 没有可用端口")]
    NoAvailablePort(u16),
    #[error("调试端口尚未就绪：{0}")]
    DebugPortNotReady(String),
    #[error("截图失败：{0}")]
    ScreenshotFailed(String),
    #[error("插件安装失败：{0}")]
    ExtensionInstallFailed(String),
    #[error("插件无效：{0}")]
    InvalidPlugin(String),
    #[error("代理配置无效：{0}")]
    InvalidProxy(String),
    #[error("状态文件错误：{0}")]
    State(String),
    #[error("文件操作失败：{0}: {1}")]
    Io(PathBuf, #[source] std::io::Error),
    #[error("MCP 服务错误：{0}")]
    Mcp(String),
    #[error("桌面后端不可用：{0}")]
    DesktopUnavailable(String),
    #[error("桌面操作失败：{0}")]
    Desktop(String),
    #[error("更新失败：{0}")]
    Update(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, YTrayError>;

impl YTrayError {
    pub fn io(path: impl Into<PathBuf>, error: std::io::Error) -> Self {
        Self::Io(path.into(), error)
    }
}

pub trait IoContext<T> {
    fn ctx(self, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoContext<T> for std::result::Result<T, std::io::Error> {
    fn ctx(self, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|error| YTrayError::io(path, error))
    }
}
