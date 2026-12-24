use std::path::Path;

#[cfg(debug_assertions)]
pub(crate) use enabled::init;

pub(crate) fn path() -> Option<&'static Path> {
    #[cfg(debug_assertions)]
    {
        enabled::LOGGER.get().map(|logger| logger.path.as_path())
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

#[cfg(all(test, not(debug_assertions)))]
mod release_tests {
    #[test]
    fn release_logging_is_compiled_out() {
        assert_eq!(log::STATIC_MAX_LEVEL, log::LevelFilter::Off);
        assert!(super::path().is_none());
    }
}

#[cfg(debug_assertions)]
mod enabled {
    use std::{
        backtrace::Backtrace,
        fs::{self, File, OpenOptions},
        io::{self, Write},
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
        time::{Instant, SystemTime, UNIX_EPOCH},
    };

    const FILE_LIMIT: u64 = 1024 * 1024;
    const MESSAGE_LIMIT: usize = 4096;
    pub(super) static LOGGER: OnceLock<Logger> = OnceLock::new();

    pub(super) struct Logger {
        pub(super) path: PathBuf,
        started: Instant,
        limit: u64,
        state: Mutex<FileState>,
    }

    struct FileState {
        file: Option<File>,
        size: u64,
    }

    fn console(line: &str) {
        // A closed stderr must not turn a diagnostic into an application failure.
        let _ = io::stderr().lock().write_all(line.as_bytes());
    }

    impl FileState {
        fn append(&mut self, path: &Path, limit: u64, line: &str) -> io::Result<()> {
            if self.size + line.len() as u64 > limit {
                self.file.take();
                let previous = path.with_file_name("debug.previous.log");
                match fs::remove_file(&previous) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                fs::rename(path, previous)?;
                self.size = 0;
            }
            if self.file.is_none() {
                self.file = Some(OpenOptions::new().create(true).append(true).open(path)?);
            }
            let file = self
                .file
                .as_mut()
                .ok_or_else(|| io::Error::other("Debug log is unavailable"))?;
            if let Err(error) = file.write_all(line.as_bytes()) {
                self.size = limit;
                return Err(error);
            }
            self.size += line.len() as u64;
            Ok(())
        }
    }

    fn single_line(message: &str) -> String {
        let mut output = String::new();
        for (index, ch) in message.chars().enumerate() {
            if index == MESSAGE_LIMIT {
                output.push_str(" [truncated]");
                break;
            }
            if ch.is_control() {
                output.extend(ch.escape_default());
            } else {
                output.push(ch);
            }
        }
        output
    }

    impl Logger {
        fn open(directory: &Path, limit: u64) -> io::Result<Self> {
            fs::create_dir_all(directory)?;
            let path = directory.join("debug.log");
            let file = OpenOptions::new().create(true).append(true).open(&path)?;
            let size = file.metadata()?.len();
            Ok(Self {
                path,
                started: Instant::now(),
                limit,
                state: Mutex::new(FileState {
                    file: Some(file),
                    size,
                }),
            })
        }

        fn line(&self, level: &str, target: &str, message: &str) -> String {
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            format!(
                "{timestamp} +{}ms [{level}] [{:?}] {target} {}\n",
                self.started.elapsed().as_millis(),
                std::thread::current().id(),
                single_line(message)
            )
        }

        fn append(&self, state: &mut FileState, line: &str) {
            if let Err(error) = state.append(&self.path, self.limit, line) {
                console(&format!(
                    "qSwitch debug log write failed at {}: {error}\n",
                    self.path.display()
                ));
            }
        }
    }

    impl log::Log for Logger {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            // Only our explicit events are safe to capture; never collect library dumps.
            metadata.level() <= log::Level::Debug
                && (metadata.target() == "qswitch" || metadata.target().starts_with("qswitch::"))
        }

        fn log(&self, record: &log::Record<'_>) {
            if !self.enabled(record.metadata()) {
                return;
            }
            let line = self.line(
                record.level().as_str(),
                record.target(),
                &record.args().to_string(),
            );
            console(&line);
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            self.append(&mut state, &line);
        }

        fn flush(&self) {
            if let Some(file) = self
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .file
                .as_mut()
                && let Err(error) = file.flush()
            {
                console(&format!(
                    "qSwitch debug log flush failed at {}: {error}\n",
                    self.path.display()
                ));
            }
        }
    }

    pub(crate) fn init(directory: &Path) -> io::Result<()> {
        LOGGER
            .set(Logger::open(directory, FILE_LIMIT).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "Cannot initialize debug logging in {}: {error}",
                        directory.display()
                    ),
                )
            })?)
            .map_err(|_| io::Error::other("Debug logging is already initialized"))?;
        let logger = LOGGER
            .get()
            .ok_or_else(|| io::Error::other("Debug logger was not initialized"))?;
        log::set_logger(logger).map_err(|error| io::Error::other(error.to_string()))?;
        log::set_max_level(log::LevelFilter::Debug);
        std::panic::set_hook(Box::new(|info| {
            // Panic payloads can contain arbitrary values; record source and stack only.
            let message = format!(
                "panic location={:?} stack={}",
                info.location(),
                Backtrace::force_capture()
            );
            if let Some(logger) = LOGGER.get() {
                let line = logger.line("ERROR", "qswitch::panic", &message);
                console(&line);
                // A panic inside the logger must not deadlock on its own mutex.
                if let Ok(mut state) = logger.state.try_lock() {
                    logger.append(&mut state, &line);
                }
            }
        }));
        log::info!(
            "logging.ready path={} max_file_bytes={FILE_LIMIT}",
            logger.path.display()
        );
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use log::Log;

        #[test]
        fn records_are_single_line_and_bounded() {
            assert_eq!(
                single_line("profile=A\nforged\r\n\tentry"),
                "profile=A\\nforged\\r\\n\\tentry"
            );
            assert!(single_line(&"x".repeat(MESSAGE_LIMIT + 50)).ends_with(" [truncated]"));
        }

        #[test]
        fn rotation_retains_only_current_and_previous_log() {
            let temp = tempfile::tempdir().unwrap();
            let logger = Logger::open(temp.path(), 500).unwrap();
            for index in 0..30 {
                logger.log(
                    &log::Record::builder()
                        .level(log::Level::Info)
                        .target("qswitch::test")
                        .args(format_args!("event={index}"))
                        .build(),
                );
            }
            logger.flush();
            let current = fs::read_to_string(&logger.path).unwrap();
            assert!(current.contains("event=29"));
            let previous = temp.path().join("debug.previous.log");
            assert!(previous.is_file());
            assert!(fs::metadata(&logger.path).unwrap().len() <= 500);
            assert!(fs::metadata(previous).unwrap().len() <= 500);
            assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 2);
            drop(logger);
            let reopened = Logger::open(temp.path(), 500).unwrap();
            reopened.log(
                &log::Record::builder()
                    .level(log::Level::Error)
                    .target("qswitch::test")
                    .args(format_args!("restarted"))
                    .build(),
            );
            assert!(
                fs::read_to_string(&reopened.path)
                    .unwrap()
                    .contains("restarted")
            );
        }

        #[test]
        fn third_party_records_are_not_captured() {
            let temp = tempfile::tempdir().unwrap();
            let logger = Logger::open(temp.path(), FILE_LIMIT).unwrap();
            logger.log(
                &log::Record::builder()
                    .level(log::Level::Error)
                    .target("some_library")
                    .args(format_args!("arbitrary third-party payload"))
                    .build(),
            );
            assert_eq!(fs::metadata(&logger.path).unwrap().len(), 0);
        }

        #[test]
        fn file_logging_failure_does_not_panic() {
            let temp = tempfile::tempdir().unwrap();
            let logger = Logger::open(temp.path(), FILE_LIMIT).unwrap();
            logger.state.lock().unwrap().file.take();
            fs::remove_file(&logger.path).unwrap();
            fs::create_dir(&logger.path).unwrap();
            logger.log(
                &log::Record::builder()
                    .level(log::Level::Error)
                    .target("qswitch::test")
                    .args(format_args!("operation.failed"))
                    .build(),
            );
            assert!(logger.path.is_dir());
        }
    }
}
