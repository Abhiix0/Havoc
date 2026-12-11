//! The job and inherited handle list are installed in the same CreateProcessW call.
//! The child never owns a job handle. Closing the supervisor's last handle kills the job.

use super::{ExecutionError, ExecutionSpec};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, c_void},
    fs::File,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::SECURITY_ATTRIBUTES,
    System::{
        JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        },
        Pipes::CreatePipe,
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

pub(super) struct Process {
    job: OwnedHandle,
    process: OwnedHandle,
}

impl Process {
    pub(super) fn spawn(spec: &ExecutionSpec) -> Result<(Self, File, File), ExecutionError> {
        if !spec.working_directory.is_absolute() || !spec.working_directory.is_dir() {
            return Err(ExecutionError::InvalidWorkingDirectory);
        }
        let application = terminated(spec.executable.as_os_str())?;
        let cwd = terminated(spec.working_directory.as_os_str())?;
        let mut argv = Vec::new();
        encode_argument(spec.executable.as_os_str(), &mut argv)?;
        for arg in &spec.args {
            argv.push(32);
            encode_argument(arg, &mut argv)?;
        }
        argv.push(0);
        if argv.len() > 32_767 {
            return Err(ExecutionError::InvalidArguments);
        }
        let env = environment(spec)?;
        let job = create_job()?;
        let (stdin, stdin_writer) = pipe()?;
        // EOF for the noninteractive child. The writer is closed before launch.
        drop(stdin_writer);
        let (stdout, stdout_writer) = pipe()?;
        let (stderr, stderr_writer) = pipe()?;
        for reader in [&stdout, &stderr] {
            // SAFETY: each reader is an owned valid pipe handle and remains open here.
            if unsafe { SetHandleInformation(reader.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0
            {
                return Err(ExecutionError::OutputFailed);
            }
        }

        let inherited = [
            stdin.as_raw_handle(),
            stdout_writer.as_raw_handle(),
            stderr_writer.as_raw_handle(),
        ];
        let jobs = [job.as_raw_handle()];
        let attributes = AttributeList::new()?;
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = inherited[0];
        startup.StartupInfo.hStdOutput = inherited[1];
        startup.StartupInfo.hStdError = inherited[2];
        startup.lpAttributeList = attributes.pointer;
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: application, cwd and argv are terminated UTF-16. argv is writable and
        // the environment is double terminated. STARTUPINFOEX is the enclosing object.
        // Both attribute arrays and their valid handles outlive the creation call.
        let created = unsafe {
            CreateProcessW(
                application.as_ptr(),
                argv.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                env.as_ptr().cast(),
                cwd.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        };
        if created == 0 {
            return Err(ExecutionError::SpawnFailed);
        }
        // SAFETY: successful CreateProcessW transfers these two live handles to the caller.
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        // SAFETY: the returned primary thread handle is distinct from the process handle.
        drop(unsafe { OwnedHandle::from_raw_handle(info.hThread) });
        Ok((
            Self { job, process },
            File::from(stdout),
            File::from(stderr),
        ))
    }

    pub(super) fn exit_code(&self) -> Result<Option<i32>, ExecutionError> {
        // SAFETY: the process handle is owned by self throughout the status queries.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: the output is a writable u32 and the process handle is still open.
                if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                    Err(ExecutionError::WaitFailed)
                } else {
                    Ok(Some(code as i32))
                }
            }
            _ => Err(ExecutionError::WaitFailed),
        }
    }

    pub(super) fn active_processes(&self) -> Result<u32, ExecutionError> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the output buffer and class match, and the job handle remains open.
        let queried = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        };
        if queried == 0 {
            Err(ExecutionError::CleanupUnverified)
        } else {
            Ok(info.ActiveProcesses)
        }
    }

    pub(super) fn terminate(&self) -> Result<(), ExecutionError> {
        // SAFETY: this is the private job created for this run. No unrelated process is assigned.
        if unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0 {
            Err(ExecutionError::CleanupUnverified)
        } else {
            Ok(())
        }
    }
}

fn create_job() -> Result<OwnedHandle, ExecutionError> {
    // SAFETY: null attributes and name create a fresh, unnamed, noninheritable job.
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(ExecutionError::SupervisionUnavailable);
    }
    // SAFETY: the non-null handle is newly owned by this function.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    info.BasicLimitInformation.ActiveProcessLimit = 8;
    // SAFETY: the limit buffer matches the requested information class.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(ExecutionError::SupervisionUnavailable);
    }
    Ok(job)
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), ExecutionError> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: 1,
        lpSecurityDescriptor: null_mut(),
    };
    let (mut reader, mut writer) = (null_mut(), null_mut());
    // SAFETY: both output pointers and the attributes structure are initialized and valid.
    if unsafe { CreatePipe(&mut reader, &mut writer, &attributes, 0) } == 0 {
        return Err(ExecutionError::OutputFailed);
    }
    // SAFETY: success transfers two distinct pipe handles to the caller.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(reader),
            OwnedHandle::from_raw_handle(writer),
        )
    })
}

struct AttributeList {
    pointer: LPPROC_THREAD_ATTRIBUTE_LIST,
    _storage: Vec<usize>,
}

impl AttributeList {
    fn new() -> Result<Self, ExecutionError> {
        let mut size = 0;
        // SAFETY: the null list requests the required size without initializing a list.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size) };
        if size == 0 {
            return Err(ExecutionError::SupervisionUnavailable);
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let pointer = storage.as_mut_ptr().cast();
        // SAFETY: storage is properly aligned, writable and large enough for the requested list.
        if unsafe { InitializeProcThreadAttributeList(pointer, 2, 0, &mut size) } == 0 {
            return Err(ExecutionError::SupervisionUnavailable);
        }
        Ok(Self {
            pointer,
            _storage: storage,
        })
    }

    fn set(&self, attribute: u32, handles: &[HANDLE]) -> Result<(), ExecutionError> {
        // SAFETY: callers retain the handle slice and the live handles through CreateProcessW.
        if unsafe {
            UpdateProcThreadAttribute(
                self.pointer,
                0,
                attribute as usize,
                handles.as_ptr().cast::<c_void>(),
                std::mem::size_of_val(handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(ExecutionError::SupervisionUnavailable);
        }
        Ok(())
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the successfully initialized list still resides in _storage.
        unsafe { DeleteProcThreadAttributeList(self.pointer) };
    }
}

fn terminated(value: &OsStr) -> Result<Vec<u16>, ExecutionError> {
    let mut wide = Vec::new();
    for unit in value.encode_wide() {
        if unit == 0 || wide.len() == 32_766 {
            return Err(ExecutionError::InvalidArguments);
        }
        wide.push(unit);
    }
    wide.push(0);
    Ok(wide)
}

// CreateProcessW requires a command-line buffer. This is CRT argv encoding and
// no shell participates. All arguments are quoted, including empty arguments.
fn encode_argument(value: &OsStr, argv: &mut Vec<u16>) -> Result<(), ExecutionError> {
    if argv.len() >= 32_766 {
        return Err(ExecutionError::InvalidArguments);
    }
    argv.push(34);
    let mut backslashes = 0;
    for unit in value.encode_wide() {
        if unit == 0 || argv.len() + backslashes >= 32_766 {
            return Err(ExecutionError::InvalidArguments);
        }
        if unit == 92 {
            backslashes += 1;
            continue;
        }
        let repeats = if unit == 34 {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        if argv.len() + repeats >= 32_766 {
            return Err(ExecutionError::InvalidArguments);
        }
        argv.extend(std::iter::repeat_n(92, repeats));
        argv.push(unit);
        backslashes = 0;
    }
    if argv.len() + backslashes * 2 >= 32_766 {
        return Err(ExecutionError::InvalidArguments);
    }
    argv.extend(std::iter::repeat_n(92, backslashes * 2));
    argv.push(34);
    Ok(())
}

fn environment(spec: &ExecutionSpec) -> Result<Vec<u16>, ExecutionError> {
    let mut entries = BTreeMap::new();
    let mut total = 2;
    for (key, value) in &spec.environment {
        let Some(key) = key.to_str().filter(|key| {
            !key.is_empty()
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        }) else {
            return Err(ExecutionError::InvalidEnvironment);
        };
        let value = terminated(value).map_err(|_| ExecutionError::InvalidEnvironment)?;
        total += key.len() + 1 + value.len();
        if total > 32_767 || entries.insert(key.to_ascii_uppercase(), value).is_some() {
            return Err(ExecutionError::InvalidEnvironment);
        }
    }
    let mut block = Vec::with_capacity(total);
    for (key, value) in entries {
        block.extend(key.encode_utf16());
        block.push(61);
        block.extend(value);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}
