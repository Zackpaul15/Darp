use std::path::PathBuf;
use std::process::Command;

const CHILD_DIR_ENV: &str = "LARP_TEST_REAL_FAULT_DIR";

fn inspect_dmp(path: &PathBuf) -> (bool, bool, Option<u32>) {
    let bytes = std::fs::read(path).expect("read .dmp");
    assert!(bytes.len() > 10_000, "dump unexpectedly small: {} bytes", bytes.len());
    assert_eq!(&bytes[..4], b"MDMP");
    let streams = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let dir_rva = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut found_threads = false;
    let mut found_modules = false;
    let mut exc_code = None;
    for i in 0..streams {
        let base = dir_rva + 12 * i;
        let stype = u32::from_le_bytes(bytes[base..base + 4].try_into().unwrap());
        let data_rva = u32::from_le_bytes(bytes[base + 8..base + 12].try_into().unwrap()) as usize;
        match stype {
            3 => found_threads = true,
            4 => found_modules = true,
            6 => {
                // MINIDUMP_EXCEPTION_STREAM: ThreadId(4), __alignment(4), ExceptionRecord.ExceptionCode(4)
                exc_code = Some(u32::from_le_bytes(
                    bytes[data_rva + 8..data_rva + 12].try_into().unwrap(),
                ));
            }
            _ => {}
        }
    }
    (found_threads, found_modules, exc_code)
}

#[test]
fn real_unhandled_access_violation_writes_crash_log_and_minidump() {
    // Child-process branch: install the real crash filter and trigger an actual
    // unhandled 0xC0000005 access violation (write to null).
    if let Ok(dir) = std::env::var(CHILD_DIR_ENV) {
        let dir = PathBuf::from(dir);
        larp_loader::report_crashes();
        larp_loader::log_crashes_to(dir.join("crashes.log"));
        larp_loader::write_dumps_to(dir).expect("configure dump dir");
        // SAFETY: intentional null-pointer write in an isolated test child process
        // to exercise the live Windows SetUnhandledExceptionFilter path.
        unsafe { std::ptr::write_volatile(std::ptr::null_mut::<u32>(), 0xDEAD_BEEF) };
        unreachable!("null write must fault");
    }

    let dir = std::env::temp_dir().join(format!("larp-minidump-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let exe = std::env::current_exe().expect("current test exe");
    let status = Command::new(exe)
        .arg("--exact")
        .arg("real_unhandled_access_violation_writes_crash_log_and_minidump")
        .arg("--nocapture")
        .env(CHILD_DIR_ENV, &dir)
        .status()
        .expect("spawn faulting child");

    assert!(!status.success(), "child process must terminate on access violation");

    let dmp: PathBuf = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "dmp"))
        .expect("a real .dmp file must be written by SetUnhandledExceptionFilter");

    assert!(
        dmp.file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("-crash.dmp"),
        "unexpected dump name: {}",
        dmp.display()
    );

    let (found_threads, found_modules, exc_code) = inspect_dmp(&dmp);
    assert!(found_threads, "missing ThreadListStream");
    assert!(found_modules, "missing ModuleListStream");
    assert_eq!(exc_code, Some(0xC000_0005), "ExceptionStream must record 0xC0000005");

    let log = std::fs::read_to_string(dir.join("crashes.log")).expect("read crashes.log");
    assert!(log.contains("0xc0000005"), "crashes.log missing exception code");
    assert!(
        log.contains(&dmp.display().to_string()),
        "crashes.log missing dump path"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
