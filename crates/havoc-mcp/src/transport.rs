//! Shared Windows endpoint checks. Both binaries must reside in the same Cargo target tree.
use std::{
    io::{self, Error},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::PathBuf,
    ptr::null_mut,
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    System::{Pipes::*, Threading::*},
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}
fn identity(pid: u32) -> io::Result<(String, u32, PathBuf)> {
    // SAFETY: handles are owned for each query and all buffers are aligned and sized in bytes.
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return Err(Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(raw);
        let mut token = null_mut();
        check(OpenProcessToken(
            process.as_raw_handle(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut buf = [0usize; 256];
        let mut size = 0;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            &mut size,
        ))?;
        let groups = &*buf.as_ptr().cast::<TOKEN_GROUPS>();
        if groups.GroupCount != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut sid = null_mut();
        check(ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid))?;
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1
        }
        let name = String::from_utf16(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        let mut session = 0u32;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            4,
            &mut size,
        ))?;
        let mut path = vec![0u16; 32768];
        size = path.len() as u32;
        check(QueryFullProcessImageNameW(
            process.as_raw_handle(),
            0,
            path.as_mut_ptr(),
            &mut size,
        ))?;
        Ok((
            name.map_err(|_| io::ErrorKind::InvalidData)?,
            session,
            PathBuf::from(
                String::from_utf16(&path[..size as usize])
                    .map_err(|_| io::ErrorKind::InvalidData)?,
            ),
        ))
    }
}
pub fn endpoint() -> io::Result<String> {
    let (sid, session, _) = identity(std::process::id())?;
    let suffix = if cfg!(test) {
        format!("-test-{}", std::process::id())
    } else {
        String::new()
    };
    Ok(format!(r"\\.\pipe\HAVOC-v1-{sid}-{session}{suffix}"))
}
pub fn verify(pipe: &impl AsRawHandle, server: bool) -> io::Result<()> {
    let mut pid = 0;
    // SAFETY: pipe remains borrowed through the PID query.
    unsafe {
        check(if server {
            GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid)
        })?;
    }
    let (sid, session, path) = identity(pid)?;
    let (own, local, exe) = identity(std::process::id())?;
    let expected = if server {
        "havoc-mcp.exe"
    } else {
        "havoc-desktop.exe"
    };
    let allowed = exe.parent().is_some_and(|dir| {
        path == dir.join(expected)
            || dir.parent().is_some_and(|root| {
                ["debug", "release"]
                    .iter()
                    .any(|mode| path == root.join(mode).join(expected))
            })
    });
    if sid != own || session != local || !allowed {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub fn listen() -> io::Result<NamedPipeServer> {
    let name = endpoint()?;
    let (sid, _, _) = identity(std::process::id())?;
    let acl: Vec<u16> = format!("D:P(A;;GRGW;;;{sid})\0").encode_utf16().collect();
    // SAFETY: descriptor lives through CreateNamedPipeW. No handle inheritance.
    unsafe {
        let mut sd = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            1,
            &mut sd,
            null_mut(),
        ))?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let result = ServerOptions::new()
            .first_pipe_instance(true)
            .max_instances(1)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(sd);
        result
    }
}

#[tokio::test]
async fn local_roundtrip_and_first_instance() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::ClientOptions,
    };
    let mut server = listen().unwrap();
    assert!(listen().is_err());
    let mut client = ClientOptions::new().open(endpoint().unwrap()).unwrap();
    server.connect().await.unwrap();
    assert!(ClientOptions::new().open(endpoint().unwrap()).is_err());
    assert!(verify(&server, true).is_err());
    assert!(verify(&client, false).is_err());
    client.write_u32_le(42).await.unwrap();
    assert_eq!(server.read_u32_le().await.unwrap(), 42);
}
