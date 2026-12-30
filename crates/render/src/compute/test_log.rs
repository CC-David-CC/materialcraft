struct TestLog;

impl log::Log for TestLog {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.level() <= log::Level::Warn || record.target().ends_with("function_device") {
            eprintln!("{}", record.args());
        }
    }

    fn flush(&self) {}
}

pub(super) fn logs() {
    static LOG: TestLog = TestLog;
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let _ = log::set_logger(&LOG);
        log::set_max_level(log::LevelFilter::Debug);
    });
}
