use fwin_win32::{MIN_SUPPORTED_BUILD, require_supported_windows, windows_version};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn host_version_is_queryable_and_supported_check_matches_the_build_rule() -> TestResult {
    let version = windows_version()?;
    assert_eq!(
        require_supported_windows().is_ok(),
        version.build >= MIN_SUPPORTED_BUILD
    );
    Ok(())
}
