use crate::CoreError;
use okm_protocol::{decode_frame_len, encode_frame};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer as TokioNamedPipeServer, ServerOptions};
use uuid::Uuid;

pub fn generate_pipe_name(pid: u32) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    format!(r"\\.\pipe\OpenKamiMod.{pid}.{}", &raw[..8])
}

pub fn generate_auth_nonce() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub struct NamedPipeServer {
    pipe_name: String,
    server: TokioNamedPipeServer,
}

impl NamedPipeServer {
    pub fn bind(pipe_name: impl Into<String>) -> Result<Self, CoreError> {
        let pipe_name = pipe_name.into();
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&pipe_name)?;
        Ok(Self { pipe_name, server })
    }

    pub fn bind_next(pipe_name: impl Into<String>) -> Result<Self, CoreError> {
        let pipe_name = pipe_name.into();
        let server = ServerOptions::new().create(&pipe_name)?;
        Ok(Self { pipe_name, server })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    pub async fn accept(self) -> Result<TokioNamedPipeServer, CoreError> {
        self.server.connect().await?;
        Ok(self.server)
    }
}

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Vec<u8>, CoreError> {
    let mut hdr = [0u8; 4];
    reader.read_exact(&mut hdr).await?;
    let len = decode_frame_len(hdr)?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    Ok(buf)
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    payload: &[u8],
) -> Result<(), CoreError> {
    let frame = encode_frame(payload)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}
