//! All WinRT and D3D objects live on one MTA thread. Only cropped JPEG bytes
//! cross the FFI boundary. A busy or unavailable worker falls back to CDP.
use std::{
    ffi::c_void,
    sync::{OnceLock, mpsc},
    time::Duration,
};
use tokio::sync::oneshot;

struct Request {
    pid: u32,
    width: i32,
    height: i32,
    result: oneshot::Sender<Vec<u8>>,
}

unsafe extern "C" {
    fn aib_wgc_capture(
        pid: u32,
        w: i32,
        h: i32,
        emit: unsafe extern "C" fn(*mut c_void, *const u8, u32),
        dest: *mut c_void,
    ) -> i32;
}

unsafe extern "C" fn copy_jpeg(dest: *mut c_void, data: *const u8, len: u32) {
    // SAFETY: the native encoder invokes this synchronously with a locked
    // HGLOBAL and the exclusive Vec pointer supplied by this worker.
    unsafe {
        let bytes = std::slice::from_raw_parts(data, len as usize);
        (*dest.cast::<Vec<u8>>()).extend_from_slice(bytes);
    }
}

static UNAVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn available() -> bool {
    !UNAVAILABLE.load(std::sync::atomic::Ordering::Relaxed)
        && std::env::var("AIB_CAPTURE").as_deref() != Ok("cdp")
}

type Capture = unsafe extern "C" fn(
    u32,
    i32,
    i32,
    unsafe extern "C" fn(*mut c_void, *const u8, u32),
    *mut c_void,
) -> i32;

fn start(
    native: Capture,
    disabled: &'static std::sync::atomic::AtomicBool,
) -> Option<mpsc::SyncSender<Request>> {
    let (tx, rx) = mpsc::sync_channel::<Request>(1);
    std::thread::Builder::new()
        .name("aib-wgc".into())
        .spawn(move || {
            let mut active = false;
            loop {
                let req = if active {
                    match rx.recv_timeout(Duration::from_millis(750)) {
                        Ok(req) => req,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            // SAFETY: PID zero releases the stream without invoking the callback.
                            unsafe {
                                native(0, 0, 0, copy_jpeg, std::ptr::null_mut());
                            }
                            active = false;
                            continue;
                        }
                    }
                } else {
                    let Ok(req) = rx.recv() else { break };
                    req
                };
                active = true;
                if req.result.is_closed() {
                    continue;
                }
                let mut jpeg = Vec::new();
                // SAFETY: no pointer is retained on return, even on native failure.
                let supported = unsafe {
                    native(
                        req.pid,
                        req.width,
                        req.height,
                        copy_jpeg,
                        std::ptr::from_mut(&mut jpeg).cast(),
                    )
                };
                if supported == 0 {
                    disabled.store(true, std::sync::atomic::Ordering::Relaxed);
                    // Drop the receiver: later requests fast-fail without probing again.
                    break;
                }
                let _ = req.result.send(jpeg);
            }
        })
        .ok()?;
    Some(tx)
}

pub(super) async fn capture(pid: u32, width: i32, height: i32) -> Option<Vec<u8>> {
    static WORKER: OnceLock<Option<mpsc::SyncSender<Request>>> = OnceLock::new();
    if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
        return None;
    }
    let tx = WORKER
        .get_or_init(|| start(aib_wgc_capture, &UNAVAILABLE))
        .as_ref()?;
    let (result, rx) = oneshot::channel();
    tx.try_send(Request {
        pid,
        width,
        height,
        result,
    })
    .ok()?;
    let data = tokio::time::timeout(Duration::from_millis(800), rx)
        .await
        .ok()?
        .ok()?;
    (data.starts_with(&[0xff, 0xd8]) && data.ends_with(&[0xff, 0xd9])).then_some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn absent_hardware_stops_future_probes() {
        static DISABLED: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn no_adapter(
            _: u32,
            _: i32,
            _: i32,
            _: unsafe extern "C" fn(*mut c_void, *const u8, u32),
            _: *mut c_void,
        ) -> i32 {
            0
        }
        let tx = start(no_adapter, &DISABLED).unwrap();
        let (result, rx) = oneshot::channel();
        assert!(
            tx.send(Request {
                pid: 1,
                width: 800,
                height: 600,
                result
            })
            .is_ok()
        );
        assert!(rx.blocking_recv().is_err());
        assert!(DISABLED.load(Ordering::Relaxed));
    }
}
