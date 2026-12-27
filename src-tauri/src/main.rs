fn main() {
    if std::env::args().any(|arg| arg == "--install-gcc-system") {
        std::process::exit(cppeditor_lib::run_elevated_gcc_install());
    }
    cppeditor_lib::run()
}
