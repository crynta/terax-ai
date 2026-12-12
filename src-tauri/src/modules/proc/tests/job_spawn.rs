use super::*;
use std::process::Stdio;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::JobObjects::{
    JobObjectBasicAccountingInformation, QueryInformationJobObject,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
};

#[test]
fn spawned_shell_enrolls_its_immediate_worker_in_the_job() {
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/C", "ping -n 30 127.0.0.1 > nul"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (child, job) = ProcessJob::spawn(&mut cmd).unwrap();

    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        let ok = unsafe {
            QueryInformationJobObject(
                job.handle,
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        if info.TotalProcesses >= 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "immediate worker did not enter the job"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    job.terminate();
    assert!(child
        .wait_timeout(Duration::from_secs(4))
        .unwrap()
        .is_some());
}
