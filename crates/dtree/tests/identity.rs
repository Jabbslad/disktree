use std::process::Command;

#[test]
fn terminal_entry_point_uses_its_own_name_and_version() {
    let run = |arg| {
        let output = Command::new(env!("CARGO_BIN_EXE_dtree"))
            .arg(arg)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(
        run("--version").trim(),
        concat!("dtree ", env!("CARGO_PKG_VERSION"))
    );
    assert!(run("--help").contains("Usage: dtree "));
}
