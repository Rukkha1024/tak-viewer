//! Local, account-only byte pipes. Each connected handle carries one exchange.
use std::fs::File;
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, PSID,
};
use windows_sys::Win32::Security::{
    AddAccessAllowedAce, EqualSid, GetTokenInformation, InitializeAcl,
    InitializeSecurityDescriptor, SetSecurityDescriptorDacl, TokenUser, ACL_REVISION,
    SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_UNLIMITED_INSTANCES,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken, OpenThread,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_TERMINATE,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

fn name(pid: u32) -> String {
    format!(r"\\.\pipe\tak_viewer.v1.{pid}")
}

// TOKEN_USER points back into its own buffer. Keep the allocation stable.
struct User(Box<[usize; 64]>);

impl User {
    fn of(process: HANDLE) -> io::Result<Self> {
        let mut token = 0;
        let mut buf = Box::new([0usize; 64]);
        unsafe {
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = OwnedHandle::from_raw_handle(token as _);
            if GetTokenInformation(
                token.as_raw_handle() as HANDLE,
                TokenUser,
                buf.as_mut_ptr().cast(),
                size_of_val(&*buf) as u32,
                &mut 0,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self(buf))
    }

    fn sid(&self) -> PSID {
        // TokenUser succeeded and the buffer is pointer-aligned.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

fn account_only<T>(protected: bool, create: impl FnOnce(&SECURITY_ATTRIBUTES) -> io::Result<T>) -> io::Result<T> {
    let user = User::of(unsafe { GetCurrentProcess() })?;
    let mut acl_buf = [0u32; 64];
    let acl = acl_buf.as_mut_ptr().cast();
    let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let sd = std::ptr::addr_of_mut!(descriptor).cast();
    // A single allow ACE for the process account. Fail closed on any setup error.
    unsafe {
        if InitializeAcl(acl, size_of_val(&acl_buf) as u32, ACL_REVISION) == 0
            || AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, user.sid()) == 0
            || InitializeSecurityDescriptor(sd, 1) == 0
            || SetSecurityDescriptorDacl(sd, 1, acl, 0) == 0
            || protected && (windows_sys::Win32::Security::SetSecurityDescriptorControl(sd, 0x1000, 0x1000) == 0
                || windows_sys::Win32::Security::SetSecurityDescriptorOwner(sd,user.sid(),0) == 0)
        {
            return Err(io::Error::last_os_error());
        }
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    create(&attributes)
}

pub(crate) fn private_file(path:&std::path::Path) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW,CREATE_NEW,FILE_SHARE_READ,FILE_SHARE_WRITE,FILE_SHARE_DELETE};
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    account_only(true,|attributes| unsafe {
        let raw = CreateFileW(wide.as_ptr(),FILE_ALL_ACCESS,FILE_SHARE_READ|FILE_SHARE_WRITE|FILE_SHARE_DELETE,
            attributes,CREATE_NEW,0,0);
        if raw == INVALID_HANDLE_VALUE { return Err(io::Error::last_os_error()); }
        Ok(File::from_raw_handle(raw as _))
    })
}

pub(crate) fn ours(file:&File) -> io::Result<bool> {
    use windows_sys::Win32::Security::{GetKernelObjectSecurity,GetSecurityDescriptorOwner,OWNER_SECURITY_INFORMATION};
    let mut buf = [0usize;64];
    let sd = buf.as_mut_ptr().cast();
    let mut owner = null_mut();
    unsafe {
        if GetKernelObjectSecurity(file.as_raw_handle() as HANDLE,OWNER_SECURITY_INFORMATION,
            sd,size_of_val(&buf) as u32,&mut 0) == 0
            || GetSecurityDescriptorOwner(sd,&mut owner,&mut 0) == 0 || owner.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(EqualSid(owner,User::of(GetCurrentProcess())?.sid()) != 0)
    }
}

// Compare the self-relative descriptor too. Windows may normalize inheritance
// flags or choose a different default owner for an elevated token.
pub(crate) fn copy_access(source: &File, stage: &File) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Security::{
        GetKernelObjectSecurity, SetKernelObjectSecurity, DACL_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        SetFileInformationByHandle, FileBasicInfo, FILE_BASIC_INFO,
    };
    const INFO: u32 = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    fn descriptor(file: &File) -> io::Result<Vec<u32>> {
        let mut words = vec![0u32; 17 * 1024];
        let mut used = 0;
        unsafe {
            if GetKernelObjectSecurity(file.as_raw_handle() as HANDLE, INFO,
                words.as_mut_ptr().cast(), (words.len() * 4) as u32, &mut used) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        words.truncate((used as usize).div_ceil(4));
        Ok(words)
    }
    let expected = descriptor(source)?;
    let mut requested = expected.clone();
    let handle = stage.as_raw_handle() as HANDLE;
    let attributes = source.metadata()?.file_attributes();
    unsafe {
        if stage.metadata()?.file_attributes() != attributes {
            let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
            basic.FileAttributes = attributes;
            if SetFileInformationByHandle(handle, FileBasicInfo, std::ptr::addr_of!(basic).cast(),
                size_of_val(&basic) as u32) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        // Request the automatic inheritance state when the source already has it.
        use windows_sys::Win32::Security::{SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERIT_REQ, SECURITY_DESCRIPTOR_RELATIVE};
        let sd = requested.as_mut_ptr().cast::<SECURITY_DESCRIPTOR_RELATIVE>();
        if (*sd).Control & SE_DACL_AUTO_INHERITED != 0 {
            (*sd).Control |= SE_DACL_AUTO_INHERIT_REQ;
        }
        if SetKernelObjectSecurity(handle, INFO, sd.cast()) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let actual = descriptor(stage)?;
    if actual != expected || stage.metadata()?.file_attributes() != attributes {
        return Err(io::Error::other("파일 권한이나 속성을 그대로 유지할 수 없어요."));
    }
    Ok(())
}

#[test]
fn windows_personal_settings_acl() {
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION, GetAce, GetKernelObjectSecurity,
        GetSecurityDescriptorDacl,
    };
    let dir = tak_core::test_support::TempDir::new("settings_acl");
    let file = private_file(&dir.join("stage")).unwrap();
    assert!(ours(&file).unwrap());
    let mut buf = [0usize;128];
    let sd = buf.as_mut_ptr().cast();
    let mut acl = null_mut();
    let mut ace = null_mut();
    let mut present = 0;
    unsafe {
        assert_ne!(GetKernelObjectSecurity(file.as_raw_handle() as HANDLE,DACL_SECURITY_INFORMATION,
            sd,size_of_val(&buf) as u32,&mut 0),0);
        assert_ne!(GetSecurityDescriptorDacl(sd,&mut present,&mut acl,&mut 0),0);
        assert!(present != 0 && !acl.is_null());
        assert_eq!((*acl).AceCount,1);
        assert_ne!(GetAce(acl,0,&mut ace),0);
        let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
        assert_eq!((*allowed).Header.AceType,0);
        let sid = std::ptr::addr_of_mut!((*allowed).SidStart).cast();
        assert_ne!(EqualSid(sid,User::of(GetCurrentProcess()).unwrap().sid()),0);
    }
}

fn serve(pid: u32, handle: impl Fn(File)) -> io::Result<()> {
    account_only(false,|attributes| serve_account(pid,handle,attributes))
}

fn serve_account(pid:u32,handle:impl Fn(File),attributes:&SECURITY_ATTRIBUTES) -> io::Result<()> {
    let path: Vec<u16> = name(pid).encode_utf16().chain([0]).collect();
    let create = |flags| unsafe {
        let raw = CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX | flags,
            PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            16384,
            16384,
            0,
            attributes,
        );
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(raw as _))
    };
    let mut listener = create(FILE_FLAG_FIRST_PIPE_INSTANCE)?;
    loop {
        let connected = unsafe {
            ConnectNamedPipe(listener.as_raw_handle() as HANDLE, null_mut()) != 0
                || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32)
        };
        // Keep the name reserved even if a client disconnects before accept.
        let stream = std::mem::replace(&mut listener, create(0)?);
        if connected {
            handle(stream);
        }
    }
}

pub(super) fn listen(pid: u32, handle: impl Fn(File) + Send + 'static) -> Result<(), String> {
    serve(pid, handle).map_err(|e| format!("창 {pid}에 명령을 받을 수 없어요. {e}"))
}

fn verify(pipe: &File, pid: u32) -> io::Result<()> {
    let mut actual = 0;
    unsafe {
        if GetNamedPipeServerProcessId(pipe.as_raw_handle() as HANDLE, &mut actual) == 0
            || actual != pid
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process == 0 {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(process as _);
        let peer = User::of(process.as_raw_handle() as HANDLE)?;
        let me = User::of(GetCurrentProcess())?;
        if EqualSid(peer.sid(), me.sid()) == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

pub(super) fn connect(pid: u32) -> Result<File, String> {
    let path = name(pid);
    let start = Instant::now();
    loop {
        match File::options()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&path)
        {
            Ok(pipe) => {
                verify(&pipe, pid)
                    .map_err(|e| format!("이 계정의 창 {pid}을 확인할 수 없어요. {e}"))?;
                return Ok(pipe);
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                if start.elapsed() >= Duration::from_secs(2) {
                    return Err(format!("창 {pid} 연결 대기 시간이 지났어요."));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(format!("창 {pid}에 연결할 수 없어요. {e}")),
        }
    }
}

// Dedicated IO worker only. Closing the sender disarms the timer. Repeat cancel
// if the deadline falls between two synchronous operations.
pub(super) fn watchdog() -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel::<()>();
    let thread = unsafe { OpenThread(THREAD_TERMINATE, 0, GetCurrentThreadId()) };
    if thread != 0 {
        let thread = unsafe { OwnedHandle::from_raw_handle(thread as _) };
        std::thread::spawn(move || {
            let mut delay = Duration::from_secs(10);
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(delay) {
                unsafe { CancelSynchronousIo(thread.as_raw_handle() as HANDLE) };
                delay = Duration::from_millis(50);
            }
        });
    }
    tx
}
