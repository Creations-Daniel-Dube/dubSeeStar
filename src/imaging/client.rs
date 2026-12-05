use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tracing::debug;

/// Port image binaire (téléobjectif).
pub const IMAGE_PORT: u16 = 4800;
/// Port image binaire (grand-angle, S30 / S30 Pro).
pub const WIDE_IMAGE_PORT: u16 = 4804;

const MAGIC: u16 = 0x03C3;
/// Assez long pour une trame Bayer 1080p (~4 Mo) sur Wi‑Fi lent.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Error)]
pub enum ImagingError {
    #[error("Flux image injoignable ({0})")]
    Unreachable(String),
    #[error("Flux image : {0}")]
    Protocol(String),
    #[error("Décodage image : {0}")]
    Decode(String),
    #[error("trame ignorée ({0})")]
    Skip(&'static str),
    #[error("Flux image déconnecté")]
    Disconnected,
}

#[derive(Debug, Clone)]
pub struct RawFrame {
    pub img_type: u8,
    pub width: u32,
    pub height: u32,
    /// Flag `is_big_endian` de l’en-tête (octet 12).
    pub big_endian: bool,
    pub payload: Vec<u8>,
}

/// Client TCP image (4800 télé / 4804 grand-angle).
pub struct ImagingClient {
    stream: TcpStream,
    next_id: u32,
    port: u16,
}

impl ImagingClient {
    pub async fn connect(ip: &str) -> Result<Self, ImagingError> {
        Self::connect_port(ip, IMAGE_PORT).await
    }

    pub async fn connect_wide(ip: &str) -> Result<Self, ImagingError> {
        Self::connect_port(ip, WIDE_IMAGE_PORT).await
    }

    pub async fn connect_port(ip: &str, port: u16) -> Result<Self, ImagingError> {
        let addr = format!("{ip}:{port}");
        let stream = timeout(Duration::from_secs(5), TcpStream::connect(&addr))
            .await
            .map_err(|_| ImagingError::Unreachable(format!("délai {addr}")))?
            .map_err(|e| ImagingError::Unreachable(format!("{addr} — {e}")))?;
        let _ = stream.set_nodelay(true);
        Ok(Self {
            stream,
            next_id: 1,
            port,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub async fn begin_streaming(&mut self) -> Result<(), ImagingError> {
        self.send_cmd("begin_streaming").await
    }

    pub async fn stop_streaming(&mut self) -> Result<(), ImagingError> {
        let _ = self.send_cmd("stop_streaming").await;
        Ok(())
    }

    pub async fn heartbeat(&mut self) -> Result<(), ImagingError> {
        self.send_cmd("test_connection").await
    }

    async fn send_cmd(&mut self, method: &str) -> Result<(), ImagingError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let line = format!("{{\"id\":{id},\"method\":\"{method}\"}}\r\n");
        self.stream
            .write_all(line.as_bytes())
            .await
            .map_err(|e| ImagingError::Unreachable(e.to_string()))?;
        self.stream
            .flush()
            .await
            .map_err(|e| ImagingError::Unreachable(e.to_string()))?;
        debug!("imaging → {method}");
        Ok(())
    }

    /// Lit la prochaine trame image (ignore JSON intercalé et les ack).
    pub async fn next_image_frame(&mut self) -> Result<RawFrame, ImagingError> {
        loop {
            let frame = self.read_one().await?;
            if frame.img_type == 0 {
                continue;
            }
            if frame.width == 0 && frame.height == 0 && frame.img_type != 4 {
                continue;
            }
            return Ok(frame);
        }
    }

    async fn read_one(&mut self) -> Result<RawFrame, ImagingError> {
        self.sync_magic().await?;
        // Octets 2..33 déjà lus après magic (on a consommé 0..1).
        let mut rest = [0u8; 32];
        self.read_exact(&mut rest).await?;
        let mut named = [0u8; 34];
        named[0] = (MAGIC >> 8) as u8;
        named[1] = (MAGIC & 0xff) as u8;
        named[2..].copy_from_slice(&rest);

        let header_size = u16::from_be_bytes([named[4], named[5]]) as usize;
        let length = u32::from_be_bytes([named[6], named[7], named[8], named[9]]) as usize;
        let big_endian = named[12] != 0;
        let img_type = named[13];
        let width = u16::from_be_bytes([named[16], named[17]]) as u32;
        let height = u16::from_be_bytes([named[18], named[19]]) as u32;

        if !(34..=256).contains(&header_size) {
            return Err(ImagingError::Protocol(format!(
                "header_size invalide ({header_size})"
            )));
        }
        let pad = header_size - 34;
        if pad > 0 {
            let mut skip = vec![0u8; pad];
            self.read_exact(&mut skip).await?;
        }
        if length > 80 * 1024 * 1024 {
            return Err(ImagingError::Protocol(format!(
                "payload trop grand ({length} octets)"
            )));
        }
        let mut payload = vec![0u8; length];
        if length > 0 {
            self.read_exact(&mut payload).await?;
        }
        Ok(RawFrame {
            img_type,
            width,
            height,
            big_endian,
            payload,
        })
    }

    async fn sync_magic(&mut self) -> Result<(), ImagingError> {
        let mut window = [0u8; 2];
        self.read_exact(&mut window[0..1]).await?;
        let mut scanned = 1usize;
        loop {
            if scanned > 2 * 1024 * 1024 {
                return Err(ImagingError::Protocol(
                    "impossible de synchroniser le flux image".into(),
                ));
            }
            self.read_exact(&mut window[1..2]).await?;
            scanned += 1;
            if u16::from_be_bytes(window) == MAGIC {
                return Ok(());
            }
            if window[0] == b'{' {
                if window[1] != b'\n' {
                    let mut b = [0u8; 1];
                    loop {
                        self.read_exact(&mut b).await?;
                        if b[0] == b'\n' {
                            break;
                        }
                    }
                }
                self.read_exact(&mut window[0..1]).await?;
                scanned += 1;
                continue;
            }
            window[0] = window[1];
        }
    }

    async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), ImagingError> {
        timeout(READ_TIMEOUT, self.stream.read_exact(buf))
            .await
            .map_err(|_| ImagingError::Protocol("délai de lecture image".into()))?
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::UnexpectedEof {
                    ImagingError::Disconnected
                } else {
                    ImagingError::Unreachable(e.to_string())
                }
            })?;
        Ok(())
    }
}
