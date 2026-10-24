use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Hyper may read beyond max_buf_size when its allocation has spare capacity.
pub(crate) struct ResponseLimit<S> {
    stream: S,
    remaining: usize,
    complete: bool,
    prefix: Vec<u8>,
    tail: [u8; 4],
}
impl<S> ResponseLimit<S> {
    pub(crate) fn new(stream: S, enabled: bool) -> Self {
        Self {
            stream,
            remaining: 32768,
            complete: !enabled,
            prefix: Vec::with_capacity(12),
            tail: [0; 4],
        }
    }
    fn consume(&mut self, bytes: &[u8]) -> io::Result<()> {
        for &byte in bytes {
            if self.complete {
                break;
            }
            self.remaining -= 1;
            if self.prefix.len() < 12 {
                self.prefix.push(byte);
            }
            self.tail.rotate_left(1);
            self.tail[3] = byte;
            if self.tail == *b"\r\n\r\n" {
                if !matches!(self.prefix.get(..9), Some(b"HTTP/1.1 " | b"HTTP/1.0 "))
                    || !self
                        .prefix
                        .get(9..12)
                        .is_some_and(|status| status.iter().all(u8::is_ascii_digit))
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid WebSocket response status line",
                    ));
                }
                let status = &self.prefix[9..12];
                if status.first() == Some(&b'1') && status != b"101" {
                    self.prefix.clear();
                    self.tail = [0; 4];
                } else {
                    self.complete = true;
                }
            }
        }
        Ok(())
    }
}
impl<S: AsyncRead + Unpin> AsyncRead for ResponseLimit<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.complete {
            return Pin::new(&mut self.stream).poll_read(cx, buf);
        }
        if self.remaining == 0 {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket response headers exceed limit",
            )));
        }
        let max = self.remaining.min(buf.remaining());
        let output = buf.initialize_unfilled_to(max);
        let mut limited = ReadBuf::new(output);
        match Pin::new(&mut self.stream).poll_read(cx, &mut limited) {
            Poll::Ready(Ok(())) => {
                let length = limited.filled().len();
                if let Err(error) = self.consume(limited.filled()) {
                    return Poll::Ready(Err(error));
                }
                buf.advance(length);
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for ResponseLimit<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
