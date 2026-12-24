use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::PathBuf,
    time::UNIX_EPOCH,
};

use fwin_path::AbsPath;
use fwin_win32::{is_trusted_journal, protect_journal};
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, READ_CONTROL,
    WRITE_DAC, WRITE_OWNER,
};

use crate::{
    FsError, Op,
    sys::{
        FileId,
        fault::{FaultInjector, FaultOperation, FaultStage},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JournalRecord {
    Folder {
        path: AbsPath,
        id: FileId,
    },
    Mkdir {
        path: AbsPath,
        id: FileId,
    },
    Create {
        path: AbsPath,
        id: FileId,
    },
    Keep {
        path: AbsPath,
        staged: AbsPath,
        id: FileId,
    },
    Stage {
        path: AbsPath,
        staged: AbsPath,
        id: FileId,
    },
    Move {
        from: AbsPath,
        to: AbsPath,
        id: FileId,
    },
    Defer {
        path: AbsPath,
        id: FileId,
    },
    Committing,
    Done,
}

impl JournalRecord {
    pub(crate) fn encode(&self) -> String {
        match self {
            Self::Folder { path, id } => format!("FOLDER\t{}\t{}", encode_path(path), id.encode()),
            Self::Mkdir { path, id } => format!("MKDIR\t{}\t{}", encode_path(path), id.encode()),
            Self::Create { path, id } => format!("CREATE\t{}\t{}", encode_path(path), id.encode()),
            Self::Keep { path, staged, id } => format!(
                "KEEP\t{}\t{}\t{}",
                encode_path(path),
                encode_path(staged),
                id.encode()
            ),
            Self::Stage { path, staged, id } => format!(
                "STAGE\t{}\t{}\t{}",
                encode_path(path),
                encode_path(staged),
                id.encode()
            ),
            Self::Move { from, to, id } => format!(
                "MOVE\t{}\t{}\t{}",
                encode_path(from),
                encode_path(to),
                id.encode()
            ),
            Self::Defer { path, id } => format!("DEFER\t{}\t{}", encode_path(path), id.encode()),
            Self::Committing => "COMMITTING".to_owned(),
            Self::Done => "DONE".to_owned(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Journal {
    path: AbsPath,
    id: String,
    file: File,
    durable: bool,
    faults: FaultInjector,
}

impl Journal {
    pub(crate) fn create(
        journal_dir: &AbsPath,
        durable: bool,
        faults: FaultInjector,
    ) -> Result<Self, FsError> {
        let timestamp = UNIX_EPOCH.elapsed().map_err(|source| FsError::Io {
            op: Op::Create,
            path: journal_dir.clone(),
            source: io::Error::other(source),
        })?;
        let name = format!("{}-{:x}.journal", std::process::id(), timestamp.as_nanos());
        let path = journal_dir.join(name).map_err(FsError::Path)?;
        let id = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".journal"))
            .ok_or_else(|| FsError::Invalid {
                path: path.clone(),
                reason: "journal name could not be represented as UTF-8".to_owned(),
            })?
            .to_owned();
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC | WRITE_OWNER);
        let file = options.open(path.as_path()).map_err(|source| FsError::Io {
            op: Op::Create,
            path: path.clone(),
            source,
        })?;
        if let Err(error) = protect_journal(&file) {
            drop(file);
            let _ = fs::remove_file(path.as_path());
            return Err(FsError::Io {
                op: Op::Create,
                path,
                source: io::Error::other(error),
            });
        }
        Ok(Self {
            path,
            id,
            file,
            durable,
            faults,
        })
    }

    pub(crate) fn open_for_recovery(
        path: &AbsPath,
        durable: bool,
        faults: FaultInjector,
    ) -> Result<(Self, Vec<JournalRecord>), FsError> {
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        let mut file = options.open(path.as_path()).map_err(|source| FsError::Io {
            op: Op::Read,
            path: path.clone(),
            source,
        })?;
        let metadata = file.metadata().map_err(|source| FsError::Io {
            op: Op::Stat,
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(FsError::Invalid {
                path: path.clone(),
                reason: "journal is not a regular file".to_owned(),
            });
        }
        let trusted = is_trusted_journal(&file).map_err(|source| FsError::Io {
            op: Op::Stat,
            path: path.clone(),
            source: io::Error::other(source),
        })?;
        if !trusted {
            return Err(FsError::Invalid {
                path: path.clone(),
                reason: "journal is not trusted; run with the appropriate elevation".to_owned(),
            });
        }
        let (records, valid_len) =
            read_records_with_valid_len(&mut file).map_err(|source| FsError::Io {
                op: Op::Read,
                path: path.clone(),
                source,
            })?;
        if valid_len as u64 != metadata.len() {
            file.set_len(valid_len as u64)
                .map_err(|source| FsError::Io {
                    op: Op::Write,
                    path: path.clone(),
                    source,
                })?;
            file.seek(SeekFrom::Start(valid_len as u64))
                .map_err(|source| FsError::Io {
                    op: Op::Write,
                    path: path.clone(),
                    source,
                })?;
            if durable {
                file.sync_all().map_err(|source| FsError::Io {
                    op: Op::Flush,
                    path: path.clone(),
                    source,
                })?;
            }
        }
        let id = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".journal"))
            .unwrap_or("recovery")
            .to_owned();
        Ok((
            Self {
                path: path.clone(),
                id,
                file,
                durable,
                faults,
            },
            records,
        ))
    }

    pub(crate) fn path(&self) -> &AbsPath {
        &self.path
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn durable(&self) -> bool {
        self.durable
    }

    pub(crate) fn append(&mut self, record: &JournalRecord) -> Result<(), FsError> {
        self.faults
            .check(FaultOperation::JournalWrite, FaultStage::Before)
            .map_err(|source| FsError::Io {
                op: Op::Write,
                path: self.path.clone(),
                source,
            })?;
        let mut line = record.encode().into_bytes();
        line.push(b'\n');
        self.file.write_all(&line).map_err(|source| FsError::Io {
            op: Op::Write,
            path: self.path.clone(),
            source,
        })?;
        self.faults
            .check(FaultOperation::JournalWrite, FaultStage::After)
            .map_err(|source| FsError::Io {
                op: Op::Write,
                path: self.path.clone(),
                source,
            })?;
        if self.durable {
            self.flush()?;
        }
        Ok(())
    }

    pub(crate) fn flush(&self) -> Result<(), FsError> {
        self.faults
            .check(FaultOperation::JournalFlush, FaultStage::Before)
            .map_err(|source| FsError::Io {
                op: Op::Flush,
                path: self.path.clone(),
                source,
            })?;
        self.file.sync_all().map_err(|source| FsError::Io {
            op: Op::Flush,
            path: self.path.clone(),
            source,
        })?;
        self.faults
            .check(FaultOperation::JournalFlush, FaultStage::After)
            .map_err(|source| FsError::Io {
                op: Op::Flush,
                path: self.path.clone(),
                source,
            })
    }
}

#[cfg(test)]
pub(crate) fn read_records(mut reader: impl Read) -> io::Result<Vec<JournalRecord>> {
    read_records_with_valid_len(&mut reader).map(|(records, _)| records)
}

fn read_records_with_valid_len(mut reader: impl Read) -> io::Result<(Vec<JournalRecord>, usize)> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    let mut records = Vec::new();
    let valid_len = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    for line in bytes[..valid_len].split_inclusive(|byte| *byte == b'\n') {
        let line = &line[..line.len() - 1];
        let text =
            std::str::from_utf8(line).map_err(|_| invalid_journal("journal line is not UTF-8"))?;
        records.push(decode_record(text)?);
    }
    Ok((records, valid_len))
}

fn decode_record(line: &str) -> io::Result<JournalRecord> {
    let fields: Vec<&str> = line.split('\t').collect();
    let record = match fields.as_slice() {
        ["FOLDER", path, id] => JournalRecord::Folder {
            path: decode_path(path)?,
            id: decode_id(id)?,
        },
        ["MKDIR", path, id] => JournalRecord::Mkdir {
            path: decode_path(path)?,
            id: decode_id(id)?,
        },
        ["CREATE", path, id] => JournalRecord::Create {
            path: decode_path(path)?,
            id: decode_id(id)?,
        },
        ["KEEP", path, staged, id] => JournalRecord::Keep {
            path: decode_path(path)?,
            staged: decode_path(staged)?,
            id: decode_id(id)?,
        },
        ["STAGE", path, staged, id] => JournalRecord::Stage {
            path: decode_path(path)?,
            staged: decode_path(staged)?,
            id: decode_id(id)?,
        },
        ["MOVE", from, to, id] => JournalRecord::Move {
            from: decode_path(from)?,
            to: decode_path(to)?,
            id: decode_id(id)?,
        },
        ["DEFER", path, id] => JournalRecord::Defer {
            path: decode_path(path)?,
            id: decode_id(id)?,
        },
        ["COMMITTING"] => JournalRecord::Committing,
        ["DONE"] => JournalRecord::Done,
        _ => return Err(invalid_journal("journal record has invalid fields")),
    };
    Ok(record)
}

fn decode_id(value: &str) -> io::Result<FileId> {
    FileId::decode(value).ok_or_else(|| invalid_journal("journal file id is invalid"))
}

fn encode_path(path: &AbsPath) -> String {
    use std::os::windows::ffi::OsStrExt;

    path.as_path()
        .as_os_str()
        .encode_wide()
        .map(|unit| format!("{unit:04X}"))
        .collect()
}

fn decode_path(value: &str) -> io::Result<AbsPath> {
    if value.is_empty() || !value.len().is_multiple_of(4) || !value.is_ascii() {
        return Err(invalid_journal("journal path encoding is invalid"));
    }
    let mut units = Vec::with_capacity(value.len() / 4);
    for chunk in value.as_bytes().as_chunks::<4>().0 {
        let chunk = std::str::from_utf8(chunk)
            .map_err(|_| invalid_journal("journal path encoding is invalid"))?;
        units.push(
            u16::from_str_radix(chunk, 16)
                .map_err(|_| invalid_journal("journal path encoding is invalid"))?,
        );
    }
    if units.contains(&0) {
        return Err(invalid_journal("journal path contains a NUL code unit"));
    }
    let path = PathBuf::from(OsString::from_wide(&units));
    AbsPath::new(path).map_err(|_| invalid_journal("journal path is not absolute"))
}

fn invalid_journal(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use std::{
        error::Error,
        fs::{self, OpenOptions},
        io::{Cursor, Write},
        path::PathBuf,
    };

    use fwin_path::AbsPath;

    use super::{Journal, JournalRecord, decode_record, read_records};
    use crate::sys::FileId;

    fn sample_records() -> Result<Vec<JournalRecord>, Box<dyn Error>> {
        let base = AbsPath::new(PathBuf::from(r"C:\journal-test"))?;
        let first = base.join("one.txt")?;
        let second = base.join("two.txt")?;
        let id = FileId {
            volume_serial: 0xAABBCCDD,
            identifier: [0x12; 16],
        };
        Ok(vec![
            JournalRecord::Folder { path: base, id },
            JournalRecord::Mkdir {
                path: first.clone(),
                id,
            },
            JournalRecord::Create {
                path: first.clone(),
                id,
            },
            JournalRecord::Keep {
                path: first.clone(),
                staged: second.clone(),
                id,
            },
            JournalRecord::Stage {
                path: first.clone(),
                staged: second.clone(),
                id,
            },
            JournalRecord::Move {
                from: first.clone(),
                to: second,
                id,
            },
            JournalRecord::Defer { path: first, id },
            JournalRecord::Committing,
            JournalRecord::Done,
        ])
    }

    #[test]
    fn records_round_trip_and_torn_last_line_is_ignored() -> Result<(), Box<dyn Error>> {
        let records = sample_records()?;
        let mut bytes = Vec::new();
        for record in &records {
            bytes.extend_from_slice(record.encode().as_bytes());
            bytes.push(b'\n');
        }
        assert_eq!(read_records(Cursor::new(&bytes))?, records);
        bytes.extend_from_slice(b"CREATE\t0000");
        assert_eq!(read_records(Cursor::new(&bytes))?, records);
        Ok(())
    }

    #[test]
    fn malformed_complete_lines_are_rejected() {
        assert!(decode_record("CREATE\t0000\tinvalid").is_err());
        assert!(read_records(Cursor::new(b"UNKNOWN\n")).is_err());
    }

    #[test]
    fn recovery_truncates_torn_tail_before_appending() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = AbsPath::new(temp.path())?;
        let mut journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        let path = journal.path().clone();
        journal.append(&JournalRecord::Committing)?;
        drop(journal);

        OpenOptions::new()
            .append(true)
            .open(path.as_path())?
            .write_all(b"COMMITTING_TORN")?;
        let (mut journal, records) =
            Journal::open_for_recovery(&path, false, crate::sys::fault::FaultInjector::default())?;
        assert_eq!(records, vec![JournalRecord::Committing]);
        journal.append(&JournalRecord::Done)?;
        drop(journal);

        let bytes = fs::read(path.as_path())?;
        assert_eq!(
            read_records(Cursor::new(&bytes))?,
            vec![JournalRecord::Committing, JournalRecord::Done]
        );
        Ok(())
    }
}
