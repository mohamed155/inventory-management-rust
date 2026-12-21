use inventory_management::smoke;

#[test]
fn mobile_smoke_exercises_migrations_and_business_operations_on_a_scratch_database() {
    let scratch_dir = std::env::temp_dir().join(format!(
        "inventory-mobile-smoke-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&scratch_dir).expect("create scratch directory");
    let database = scratch_dir.join("smoke.db");

    let report = smoke::run(&database).expect("smoke scenario succeeds");

    assert!(report.steps.contains(&"migrations".to_owned()));
    assert!(report.steps.contains(&"create_purchase".to_owned()));
    assert!(report.steps.contains(&"create_sale".to_owned()));
    assert!(report.steps.contains(&"record_payment".to_owned()));
    assert!(report.steps.contains(&"verify_payments".to_owned()));
    assert!(report.steps.contains(&"delete_sale".to_owned()));
    assert!(report.steps.contains(&"verify_totals".to_owned()));
    assert!(report.backend_local_utc_offset.starts_with(['+', '-']));
    assert!(database.is_file());
}
