use super::{Call, Sender, dev, forward, handle};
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
    Security::{
        EqualSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, SECURITY_IDENTIFICATION,
    },
    System::{
        Pipes::*,
        Threading::{
            CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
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

// The pipe name is machine-wide. Check both ends before sharing an IPC address
// or connecting back, even when the peer knows our application ID.
fn same_user(pid: u32) -> io::Result<()> {
    fn user(process: windows_sys::Win32::Foundation::HANDLE) -> io::Result<Box<[usize]>> {
        let mut token = null_mut();
        // SAFETY: caller retains the process handle. The aligned allocation holds
        // TOKEN_USER and its inline SID; keep both alive through EqualSid.
        unsafe {
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = OwnedHandle::from_raw_handle(token);
            let bytes = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
            let mut data = vec![0usize; bytes.div_ceil(size_of::<usize>())].into_boxed_slice();
            let mut len = 0;
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                data.as_mut_ptr().cast(),
                bytes as u32,
                &mut len,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(data)
        }
    }
    // SAFETY: own the opened process exactly once. Both buffers retain their SIDs.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let peer = OwnedHandle::from_raw_handle(handle);
        let a = user(peer.as_raw_handle())?;
        let b = user(GetCurrentProcess())?;
        if EqualSid(
            (*a.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

fn connect(name: &str, launch: bool) -> io::Result<File> {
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
                    if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    same_user(pid)?;
                    if launch {
                        AllowSetForegroundWindow(pid);
                    }
                }
                return Ok(pipe);
            }
            Err(error) => {
                let code = error.raw_os_error().map(|code| code as u32);
                if Instant::now() >= deadline
                    || !(code == Some(ERROR_PIPE_BUSY)
                        || (launch && code == Some(ERROR_FILE_NOT_FOUND)))
                {
                    return Err(error);
                }
                thread::sleep(Duration::from_millis(20));
            }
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
    let mut pid = 0;
    // SAFETY: raw remains live and connected, pid is writable.
    let result = if unsafe { GetNamedPipeClientProcessId(raw, &mut pid) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        same_user(pid).and_then(|()| pipe.read(buf))
    };
    // SAFETY: disconnect the client before accepting the next launch.
    unsafe {
        DisconnectNamedPipe(raw);
    }
    result
}

fn pipe_name(slot: u32) -> String {
    let mut name = format!(r"\\.\pipe\{APP_ID}-Named-Pipe");
    if slot != 0 {
        name.push_str(&format!("-{slot}"));
    }
    name
}

pub(super) fn send(slot: u32, url: &str) -> Result<()> {
    Ok(connect(&pipe_name(slot), false)?.write_all(url.as_bytes())?)
}

pub(super) fn start(paths: &[PathBuf], tx: Sender<Call>, slot: Option<dev::Slot>) -> Result<bool> {
    let name = pipe_name(slot.as_ref().map_or(0, |s| s.number));
    let mutex = if slot.is_none() { claim()? } else { None };
    if slot.is_none() && mutex.is_none() {
        let mut pipe = connect(&name, true)?;
        forward(paths, |url| Ok(pipe.write_all(url.as_bytes())?))?;
        return Ok(false);
    };
    let mut pipe = listen(&name)?;
    thread::Builder::new()
        .name("note-instance".into())
        .spawn(move || {
            let _ownership = (mutex, slot);
            let mut buf = [0; 1024];
            loop {
                match receive(&mut pipe, &mut buf) {
                    Ok(len) => {
                        if let Err(error) = handle(&buf[..len], &tx) {
                            log::warn!("Note IPC request failed: {error:#}");
                        }
                    }
                    Err(error) => log::warn!("Note pipe read failed: {error}"),
                }
            }
        })?;
    Ok(true)
}
