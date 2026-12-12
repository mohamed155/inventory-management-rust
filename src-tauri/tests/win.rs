use inventory_management::win::{
    build_run_as_wrapper, encode_powershell, map_elevated_exit_code, parse_reg_query_value,
    parse_tasklist_output, registry_view_args, ElevatedOutcome,
};

#[test]
fn parses_tasklist_csv_rows_and_ignores_empty_or_localized_output() {
    assert!(parse_tasklist_output("\n\r\n").is_empty());
    assert!(parse_tasklist_output(
        "INFO: No tasks are running which match the specified criteria.\n"
    )
    .is_empty());

    let one = parse_tasklist_output(
        "\"inventory-management.exe\",\"4180\",\"Console\",\"1\",\"10,240 K\"\n",
    );
    assert_eq!(one.len(), 1);
    assert_eq!(one[0][0], "inventory-management.exe");

    let three = parse_tasklist_output(concat!(
        "\"Inventory Management.exe\",\"100\",\"Console\",\"1\",\"1,000 K\"\n",
        "\"Inventory Management.exe\",\"101\",\"Console\",\"1\",\"2,000 K\"\n",
        "\"other.exe\",\"102\",\"Console\",\"1\",\"3,000 K\"\n",
        "INFO: localized no-tasks message\n",
        "\n",
    ));
    assert_eq!(three.len(), 3);
}

#[test]
fn parses_reg_sz_value_and_missing_key_and_exposes_both_registry_views() {
    let output = concat!(
        "\nHKEY_LOCAL_MACHINE\\Software\\Inventory Management\n",
        "    DisplayVersion    REG_SZ    3.0.0\n",
    );
    assert_eq!(
        parse_reg_query_value(output, "DisplayVersion", ""),
        Some("3.0.0".to_owned())
    );
    assert_eq!(
        parse_reg_query_value(
            "",
            "DisplayVersion",
            "ERROR: The system was unable to find the specified registry key or value."
        ),
        None
    );
    assert_eq!(registry_view_args(), ["/reg:64", "/reg:32"]);
}

#[test]
fn run_as_wrapper_uses_elevation_waits_and_preserves_child_exit_code() {
    let wrapper = build_run_as_wrapper("VwBvAHcAdAAtAE8AdQB0AHAAdQB0ACAAbwBrAA==");
    assert!(wrapper.contains("Start-Process"));
    assert!(wrapper.contains("-Verb RunAs"));
    assert!(wrapper.contains("-WindowStyle Hidden"));
    assert!(wrapper.contains("-Wait -PassThru"));
    assert!(wrapper.contains("1223"));
    assert!(wrapper.contains("$child.ExitCode"));
    assert_eq!(map_elevated_exit_code(1223), ElevatedOutcome::Cancelled);
    assert_eq!(map_elevated_exit_code(17), ElevatedOutcome::Exited(17));
}

#[test]
fn powershell_encoding_is_utf16le_then_base64() {
    assert_eq!(
        encode_powershell("Write-Output 'hi'"),
        "VwByAGkAdABlAC0ATwB1AHQAcAB1AHQAIAAnAGgAaQAnAA=="
    );
}
