use super::{Open, Sender, forward, handle};
use anyhow::Result;
use release_channel::APP_ID;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        GetLastError, INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, SECURITY_IDENTIFICATION,
    },
    System::{Pipes::*, Threading::CreateMutexW},
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

fn claim() -> io::Result<Option<OwnedHandle>> {
    let name: Vec<u16> = format!("Local\\{APP_ID}-Instance-Mutex\0")
        .encode_utf16()
        .collect();
    // SAFETY: name is NUL-terminated. Capture the creation status before
    // another Win32 call, then own the handle for the listener lifetime.
    unsafe {
        let mutex = CreateMutexW(null(), 0, name.as_ptr());
        if mutex.is_null() {
            return Err(io::Error::last_os_error());
        }
        let first = GetLastError() != ERROR_ALREADY_EXISTS;
        Ok(first.then_some(OwnedHandle::from_raw_handle(mutex)))
    }
}

fn connect(name: &str) -> io::Result<File> {
    // Creation of the pipe follows the mutex. Wait for startup and concurrent launches.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match OpenOptions::new()
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Ok(pipe) => {
                let mut pid = 0;
                // SAFETY: the file owns a live pipe and pid is writable.
                unsafe {
                    if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) != 0 {
                        AllowSetForegroundWindow(pid);
                    }
                }
                return Ok(pipe);
            }
            Err(error)
                if Instant::now() < deadline
                    && matches!(
                        error.raw_os_error().map(|code| code as u32),
                        Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY)
                    ) =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

fn listen(name: &str) -> io::Result<File> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: the name is terminated and the default security descriptor
    // is used. The returned handle is transferred exactly once into File.
    unsafe {
        let pipe = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            1024,
            0,
            null(),
        );
        if pipe == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(pipe))
    }
}

fn receive(pipe: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let raw = pipe.as_raw_handle();
    // SAFETY: pipe owns a synchronous server handle throughout this call.
    unsafe {
        if ConnectNamedPipe(raw, null_mut()) == 0 && GetLastError() != ERROR_PIPE_CONNECTED {
            let error = io::Error::last_os_error();
            DisconnectNamedPipe(raw);
            return Err(error);
        }
    }
    let result = pipe.read(buf);
    // SAFETY: disconnect the client before accepting the next launch.
    unsafe {
        DisconnectNamedPipe(raw);
    }
    result
}

pub(super) fn start(paths: &[PathBuf], tx: Sender<Open>) -> Result<bool> {
    let name = format!(r"\\.\pipe\{APP_ID}-Named-Pipe");
    let Some(mutex) = claim()? else {
        let mut pipe = connect(&name)?;
        forward(paths, |url| Ok(pipe.write_all(url.as_bytes())?))?;
        return Ok(false);
    };
    let mut pipe = listen(&name)?;
    thread::Builder::new()
        .name("note-instance".into())
        .spawn(move || {
            let _mutex = mutex;
            let mut buf = [0; 1024];
            loop {
                match receive(&mut pipe, &mut buf) {
                    Ok(len) => {
                        if let Err(error) = handle(&buf[..len], &tx) {
                            log::warn!("Note launch request failed: {error:#}");
                        }
                    }
                    Err(error) => log::warn!("Note pipe read failed: {error}"),
                }
            }
        })?;
    Ok(true)
}
