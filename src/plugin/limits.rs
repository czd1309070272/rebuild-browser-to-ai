//! Applied only inside the short-lived worker, before it reads any plugin data.
//! These OS limits do not prevent network access or file reads. That boundary
//! depends on QuickJS not exposing I/O APIs to the plugin.
use std::{
    io,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Security::*,
    System::{
        JobObjects::*,
        SystemServices::SE_GROUP_INTEGRITY,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn restrict() -> io::Result<()> {
    // SAFETY: pointers refer to initialized objects for the duration of each synchronous
    // Windows call. The worker owns both handles and exits on any failure.
    unsafe {
        let process = GetCurrentProcess();
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_PROCESS_TIME;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.BasicLimitInformation.PerProcessUserTimeLimit = 10 * 10_000_000;
        limits.ProcessMemoryLimit = 128 * 1024 * 1024;
        check(SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ))?;
        check(AssignProcessToJobObject(job, process))?;
        CloseHandle(job);
        let mut token = null_mut();
        check(OpenProcessToken(
            process,
            TOKEN_ADJUST_DEFAULT | TOKEN_QUERY,
            &mut token,
        ))?;
        let mut sid = [0u32; 20];
        let mut len = size_of_val(&sid) as u32;
        check(CreateWellKnownSid(
            WinLowLabelSid,
            null_mut(),
            sid.as_mut_ptr().cast(),
            &mut len,
        ))?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid.as_mut_ptr().cast(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        check(SetTokenInformation(
            token,
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32 + len,
        ))?;
        CloseHandle(token);
    }
    Ok(())
}
