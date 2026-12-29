#![allow(clippy::disallowed_methods)]

use std::{
    error::Error,
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use fwin_fs::{CopyOptions, Event, Existing, Fs, FsError, Preserve, Progress, Verify, Written};
use std::os::windows::fs::MetadataExt;

#[cfg(feature = "test-hooks")]
use fwin_fs::RetryPolicy;
#[cfg(feature = "test-hooks")]
use std::time::Duration;

fn copy_options(existing: Existing, verify: Verify) -> CopyOptions {
    CopyOptions {
        existing,
        preserve: Preserve::default(),
        verify,
    }
}

fn journal_path(root: &Path) -> PathBuf {
    root.join(".fwin-journal")
}

#[test]
fn copy_honors_existing_policies_and_rollback() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let destination = temp.path().join("destination.txt");
    fs::write(&source, b"new file contents")?;
    fs::write(&destination, b"original contents")?;
    let fs_api = Fs::new(journal_path(temp.path()))?;

    let mut transaction = fs_api.begin()?;
    let error = transaction
        .copy_file(
            &source,
            &destination,
            &copy_options(Existing::Fail, Verify::None),
        )
        .err()
        .ok_or_else(|| std::io::Error::other("Fail must reject an existing target"))?;
    assert!(matches!(error, FsError::AlreadyExists(_)));
    assert_eq!(fs::read(&destination)?, b"original contents");

    let mut transaction = fs_api.begin()?;
    assert_eq!(
        transaction.copy_file(
            &source,
            &destination,
            &copy_options(Existing::Skip, Verify::None),
        )?,
        Written::Skipped
    );
    let report = transaction.commit()?;
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(fs::read(&destination)?, b"original contents");

    let mut transaction = fs_api.begin()?;
    assert_eq!(
        transaction.copy_file(
            &source,
            &destination,
            &copy_options(Existing::Replace, Verify::Content),
        )?,
        Written::Replaced
    );
    assert_eq!(fs::read(&destination)?, b"new file contents");
    transaction.rollback()?;
    assert_eq!(fs::read(&destination)?, b"original contents");

    let mut transaction = fs_api.begin()?;
    assert_eq!(
        transaction.copy_file(
            &source,
            &destination,
            &copy_options(Existing::Replace, Verify::Size),
        )?,
        Written::Replaced
    );
    let report = transaction.commit()?;
    assert_eq!(report.bytes, b"new file contents".len() as u64);
    assert_eq!(fs::read(&destination)?, b"new file contents");
    Ok(())
}

#[test]
fn dry_run_copy_reads_virtual_source_without_touching_disk() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("planned-source.txt");
    let destination = temp.path().join("planned-copy.txt");
    let fs_api = Fs::new(journal_path(temp.path()))?.dry_run(true);
    let mut transaction = fs_api.begin()?;
    transaction.write(&source, b"planned bytes", Existing::Fail)?;
    transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Fail, Verify::Content),
    )?;
    assert_eq!(transaction.read_to_string(&destination)?, "planned bytes");
    let report = transaction.commit()?;

    assert!(report.dry_run);
    assert_eq!(report.bytes, (b"planned bytes".len() * 2) as u64);
    assert!(!source.exists());
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn dry_run_copy_uses_new_identity_after_overwriting_a_hard_link_source()
-> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let destination = temp.path().join("hard-link.txt");
    fs::write(&source, b"original bytes")?;
    fs::hard_link(&source, &destination)?;
    let fs_api = Fs::new(journal_path(temp.path()))?.dry_run(true);
    let mut transaction = fs_api.begin()?;
    transaction.write(&source, b"new bytes", Existing::Replace)?;
    transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Replace, Verify::Content),
    )?;

    assert_eq!(transaction.read_to_string(&destination)?, "new bytes");
    transaction.commit()?;
    assert_eq!(fs::read(&source)?, b"original bytes");
    assert_eq!(fs::read(&destination)?, b"original bytes");
    Ok(())
}

#[test]
fn dry_run_rename_uses_new_identity_after_overwriting_a_hard_link_source()
-> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let destination = temp.path().join("hard-link.txt");
    fs::write(&source, b"original bytes")?;
    fs::hard_link(&source, &destination)?;
    let fs_api = Fs::new(journal_path(temp.path()))?.dry_run(true);
    let mut transaction = fs_api.begin()?;
    transaction.write(&source, b"new bytes", Existing::Replace)?;
    transaction.rename(&source, &destination, Existing::Replace)?;

    assert_eq!(transaction.read_to_string(&destination)?, "new bytes");
    transaction.commit()?;
    assert_eq!(fs::read(&source)?, b"original bytes");
    assert_eq!(fs::read(&destination)?, b"original bytes");
    Ok(())
}

#[test]
fn copy_rejects_a_different_path_to_the_same_file_identity() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let hard_link = temp.path().join("hard-link.txt");
    fs::write(&source, b"same file")?;
    fs::hard_link(&source, &hard_link)?;
    let fs_api = Fs::new(journal_path(temp.path()))?;
    let mut transaction = fs_api.begin()?;
    let error = transaction
        .copy_file(
            &source,
            &hard_link,
            &copy_options(Existing::Replace, Verify::None),
        )
        .err()
        .ok_or_else(|| std::io::Error::other("copying one file onto itself must fail"))?;
    assert!(matches!(error, FsError::Invalid { .. }));
    assert_eq!(fs::read(&source)?, b"same file");
    assert_eq!(fs::read(&hard_link)?, b"same file");
    Ok(())
}

#[test]
fn copy_preserves_readonly_source_target_and_timestamps() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("readonly-source.txt");
    let destination = temp.path().join("readonly-target.txt");
    fs::write(&source, b"read-only source")?;
    fs::write(&destination, b"old target")?;
    let mut source_permissions = fs::metadata(&source)?.permissions();
    source_permissions.set_readonly(true);
    fs::set_permissions(&source, source_permissions)?;
    let mut target_permissions = fs::metadata(&destination)?.permissions();
    target_permissions.set_readonly(true);
    fs::set_permissions(&destination, target_permissions)?;
    let source_metadata = fs::metadata(&source)?;

    let fs_api = Fs::new(journal_path(temp.path()))?;
    let mut transaction = fs_api.begin()?;
    transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Replace, Verify::Content),
    )?;
    transaction.commit()?;

    let destination_metadata = fs::metadata(&destination)?;
    assert_eq!(fs::read(&destination)?, b"read-only source");
    assert_eq!(
        destination_metadata.creation_time(),
        source_metadata.creation_time()
    );
    assert_eq!(
        destination_metadata.last_access_time(),
        source_metadata.last_access_time()
    );
    assert_eq!(
        destination_metadata.last_write_time(),
        source_metadata.last_write_time()
    );

    for path in [&source, &destination] {
        let output = Command::new("attrib").arg("-R").arg(path).output()?;
        assert!(output.status.success());
    }
    Ok(())
}

#[test]
fn copy_file_carries_alternate_data_streams() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let destination = temp.path().join("destination.txt");
    fs::write(&source, b"unnamed stream")?;
    fs::write(
        format!("{}:fwin-copy-test", source.display()),
        b"alternate data",
    )?;
    let fs_api = Fs::new(journal_path(temp.path()))?;
    let mut transaction = fs_api.begin()?;
    transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Fail, Verify::Content),
    )?;
    transaction.commit()?;

    assert_eq!(
        fs::read(format!("{}:fwin-copy-test", destination.display()))?,
        b"alternate data"
    );
    Ok(())
}

#[test]
fn copy_preserves_dacl_and_inheritance_protection() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("protected-source.txt");
    let destination = temp.path().join("protected-copy.txt");
    fs::write(&source, b"protected source")?;
    let result = Command::new("icacls")
        .arg(&source)
        .arg("/inheritance:d")
        .output()?;
    assert!(result.status.success());

    let fs_api = Fs::new(journal_path(temp.path()))?;
    let mut transaction = fs_api.begin()?;
    transaction.copy_file(
        &source,
        &destination,
        &CopyOptions {
            preserve: Preserve {
                security: true,
                ..Preserve::default()
            },
            ..copy_options(Existing::Fail, Verify::None)
        },
    )?;
    transaction.commit()?;

    fn acl_entries(path: &Path) -> Result<Vec<String>, Box<dyn Error>> {
        let output = Command::new("icacls").arg(path).output()?;
        if !output.status.success() {
            return Err(std::io::Error::other("icacls failed to inspect an ACL").into());
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .skip(1)
            .filter(|line| !line.contains("Successfully processed"))
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    assert_eq!(acl_entries(&source)?, acl_entries(&destination)?);
    Ok(())
}

#[test]
fn copy_preserves_owner_and_group_or_requires_restore_privilege() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("owner-source.txt");
    let destination = temp.path().join("owner-copy.txt");
    fs::write(&source, b"owner and group")?;
    let fs_api = Fs::new(journal_path(temp.path()))?;
    let mut transaction = fs_api.begin()?;
    let result = transaction.copy_file(
        &source,
        &destination,
        &CopyOptions {
            preserve: Preserve {
                owner: true,
                ..Preserve::default()
            },
            ..copy_options(Existing::Fail, Verify::Content)
        },
    );

    match result {
        Ok(_) => {
            transaction.commit()?;
            assert!(owner_and_group_match(&source, &destination)?);
            assert_eq!(fs::read(&destination)?, b"owner and group");
        }
        Err(FsError::PrivilegeRequired { privilege }) => {
            assert_eq!(privilege, "SeRestorePrivilege");
            assert!(!destination.exists());
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[test]
fn content_verification_rejects_a_source_tampered_during_verification() -> Result<(), Box<dyn Error>>
{
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("changing-source.bin");
    let destination = temp.path().join("changing-copy.bin");
    let size = 32 * 1024 * 1024;
    fs::write(&source, vec![0x11; size])?;

    let source_for_observer = source.clone();
    let changed_source = Arc::new(AtomicBool::new(false));
    let observed_changed_source = changed_source.clone();
    let fs_api = Fs::new(journal_path(temp.path()))?.on_event(move |event: &Event<'_>| {
        if matches!(
            event,
            Event::Progress {
                progress: Progress::Verifying { done, total },
                ..
            } if done < total
        ) && !observed_changed_source.load(Ordering::Acquire)
        {
            let changed = (|| -> std::io::Result<()> {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .open(&source_for_observer)?;
                file.seek(SeekFrom::End(-1))?;
                file.write_all(&[0x22])
            })();
            observed_changed_source.store(changed.is_ok(), Ordering::Release);
        }
    });

    let mut transaction = fs_api.begin()?;
    let result = transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Fail, Verify::Content),
    );

    assert!(
        changed_source.load(Ordering::Acquire),
        "the generated source should be mutable at final copy progress"
    );
    assert!(matches!(result, Err(FsError::VerifyFailed { .. })));
    assert!(!destination.exists());
    Ok(())
}

fn owner_and_group_match(source: &Path, destination: &Path) -> Result<bool, Box<dyn Error>> {
    let source = source.to_string_lossy().replace('\'', "''");
    let destination = destination.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$source = Get-Acl -LiteralPath '{source}'; $destination = Get-Acl -LiteralPath '{destination}'; if ($source.Owner -eq $destination.Owner -and $source.Group -eq $destination.Group) {{ 'MATCH' }} else {{ 'MISMATCH' }}"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(script)
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "Get-Acl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
        .into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "MATCH")
}

#[test]
fn large_copy_reports_a_final_progress_event() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("large-source.bin");
    let destination = temp.path().join("large-copy.bin");
    let bytes = 32 * 1024 * 1024;
    fs::write(&source, vec![0x5a; bytes])?;
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = events.clone();
    let fs_api = Fs::new(journal_path(temp.path()))?.on_event(move |event: &Event<'_>| {
        if let Event::Progress { progress, .. } = event {
            observed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(*progress);
        }
    });
    let mut transaction = fs_api.begin()?;
    transaction.copy_file(
        &source,
        &destination,
        &copy_options(Existing::Fail, Verify::None),
    )?;
    transaction.commit()?;

    let events = events
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(matches!(
        events.last(),
        Some(Progress::Bytes { done, total }) if done == total && *total == bytes as u64
    ));
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[test]
fn copy_retries_error_32_but_not_error_2() -> Result<(), Box<dyn Error>> {
    use fwin_fs::test_hooks::{Fault, FaultAction, FaultOperation, FaultStage};

    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    let retry_destination = temp.path().join("retry.txt");
    let nonretry_destination = temp.path().join("no-retry.txt");
    fs::write(&source, b"retry me")?;
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = events.clone();
    let retry_fs = Fs::new(journal_path(temp.path()))?
        .with_faults(vec![Fault {
            operation: FaultOperation::Copy,
            call: 1,
            repeat: 0,
            stage: FaultStage::Before,
            action: FaultAction::Fail { os_error: 32 },
        }])
        .retry_policy(RetryPolicy {
            attempts: 2,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        })
        .on_event(move |event: &Event<'_>| {
            if let Event::Retrying { .. } = event {
                observed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(());
            }
        });
    let mut transaction = retry_fs.begin()?;
    assert_eq!(
        transaction.copy_file(
            &source,
            &retry_destination,
            &copy_options(Existing::Fail, Verify::None),
        )?,
        Written::Created
    );
    transaction.commit()?;
    assert_eq!(
        events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );

    let no_retry_events = Arc::new(Mutex::new(Vec::new()));
    let observed = no_retry_events.clone();
    let no_retry_fs = Fs::new(journal_path(temp.path()))?
        .with_faults(vec![Fault {
            operation: FaultOperation::Copy,
            call: 1,
            repeat: 0,
            stage: FaultStage::Before,
            action: FaultAction::Fail { os_error: 2 },
        }])
        .retry_policy(RetryPolicy {
            attempts: 2,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        })
        .on_event(move |event: &Event<'_>| {
            if let Event::Retrying { .. } = event {
                observed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(());
            }
        });
    let mut transaction = no_retry_fs.begin()?;
    assert!(
        transaction
            .copy_file(
                &source,
                &nonretry_destination,
                &copy_options(Existing::Fail, Verify::None),
            )
            .is_err()
    );
    assert!(
        no_retry_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
    assert!(!nonretry_destination.exists());
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[test]
fn cancellation_removes_partial_copy_and_failure_keeps_target_unchanged()
-> Result<(), Box<dyn Error>> {
    use fwin_fs::test_hooks::{Fault, FaultAction, FaultOperation, FaultStage};

    let temp = tempfile::tempdir()?;
    let source = temp.path().join("large-source.bin");
    let destination = temp.path().join("destination.bin");
    fs::write(&source, vec![0x64; 32 * 1024 * 1024])?;
    let cancel = fwin_fs::CancelToken::new();
    let observer_cancel = cancel.clone();
    let fs_api = Fs::new(journal_path(temp.path()))?
        .cancel_token(cancel)
        .on_event(move |event: &Event<'_>| {
            if matches!(
                event,
                Event::Progress {
                    progress: Progress::Bytes { .. },
                    ..
                }
            ) {
                observer_cancel.cancel();
            }
        });
    let mut transaction = fs_api.begin()?;
    let error = transaction
        .copy_file(
            &source,
            &destination,
            &copy_options(Existing::Fail, Verify::None),
        )
        .err()
        .ok_or_else(|| std::io::Error::other("observer cancellation must stop the copy"))?;
    assert!(matches!(error, FsError::Cancelled));
    assert!(!destination.exists());

    let existing = temp.path().join("existing.bin");
    fs::write(&existing, b"keep me")?;
    let fault_fs = Fs::new(journal_path(temp.path()).join("faults"))?.with_faults(vec![Fault {
        operation: FaultOperation::Copy,
        call: 1,
        repeat: 0,
        stage: FaultStage::Before,
        action: FaultAction::Fail { os_error: 2 },
    }]);
    let mut transaction = fault_fs.begin()?;
    assert!(
        transaction
            .copy_file(
                &source,
                &existing,
                &copy_options(Existing::Replace, Verify::None),
            )
            .is_err()
    );
    assert_eq!(fs::read(&existing)?, b"keep me");
    Ok(())
}

#[cfg(feature = "test-hooks")]
#[test]
fn crash_during_copy_recovers_staging_without_publishing() -> Result<(), Box<dyn Error>> {
    use fwin_fs::test_hooks::{Fault, FaultAction, FaultOperation, FaultStage};

    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.bin");
    let destination = temp.path().join("destination.bin");
    let journal = journal_path(temp.path());
    fs::write(&source, b"complete source")?;
    let fs_api = Fs::new(journal.clone())?.with_faults(vec![Fault {
        operation: FaultOperation::Copy,
        call: 1,
        repeat: 0,
        stage: FaultStage::After,
        action: FaultAction::Crash,
    }]);
    let mut transaction = fs_api.begin()?;
    assert!(
        transaction
            .copy_file(
                &source,
                &destination,
                &copy_options(Existing::Fail, Verify::None),
            )
            .is_err()
    );
    assert!(!destination.exists());

    let recovery_fs = Fs::new(journal)?;
    recovery_fs.begin()?.commit()?;
    assert!(source.exists());
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn cross_volume_file_rename_uses_copy_and_deferred_source_removal() -> Result<(), Box<dyn Error>> {
    let Some(other_volume) = std::env::var_os("FWIN_TEST_OTHER_VOLUME") else {
        return Ok(());
    };
    let source_root = tempfile::tempdir()?;
    let destination_root = tempfile::tempdir_in(other_volume)?;
    let source = source_root.path().join("move-me.bin");
    let destination = destination_root.path().join("moved.bin");
    fs::write(&source, b"cross-volume contents")?;
    let fs_api = Fs::new(journal_path(source_root.path()))?;
    let mut transaction = fs_api.begin()?;
    assert_eq!(
        transaction.rename(&source, &destination, Existing::Fail)?,
        Written::Created
    );
    assert!(source.exists(), "source is deferred until commit");
    transaction.commit()?;
    assert!(!source.exists());
    assert_eq!(fs::read(&destination)?, b"cross-volume contents");
    Ok(())
}
