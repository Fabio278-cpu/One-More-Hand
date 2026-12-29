//! Lettura e scrittura di frame su socket TCP (lato PC).

use crate::error::Error;
use crate::Result;
use crate::protocol::{try_decode_frame, FRAME_LEN_LEN};
use bytes::{Buf, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Legge un frame completo da `stream`, accumulando i byte in `buf`.
/// `buf` può contenere dati residui di letture precedenti.
pub async fn read_frame<R>(stream: &mut R, buf: &mut BytesMut) -> Result<Vec<u8>>
where
    R: AsyncRead + Unpin + ?Sized,
{
    loop {
        if let Some((payload, consumed)) = try_decode_frame(buf)? {
            buf.advance(consumed);
            return Ok(payload);
        }
        let before = buf.len();
        stream.read_buf(buf).await.map_err(Error::Io)?;
        if buf.len() == before {
            // EOF senza un frame completo
            return Err(Error::ConnectionClosed);
        }
    }
}

/// Scrive un payload come frame su `stream`.
pub async fn write_frame<W>(stream: &mut W, payload: &[u8]) -> Result<()>
where
    W: AsyncWrite + Unpin + ?Sized,
{
    let mut head = [0u8; FRAME_LEN_LEN];
    head.copy_from_slice(&(payload.len() as u32).to_be_bytes());
    stream.write_all(&head).await.map_err(Error::Io)?;
    stream.write_all(payload).await.map_err(Error::Io)?;
    stream.flush().await.map_err(Error::Io)?;
    Ok(())
}
