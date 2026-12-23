//! Backend error reporting (spec 007, US6, research R8): the allowlist, the classification of error
//! codes, and when reporting is off.

use std::collections::BTreeMap;

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::reporting::{init_with, rewrite_user_path, scrub_event, should_capture};
use sentry::protocol::{
    Breadcrumb, ClientSdkInfo, Context, DeviceContext, Event, Exception, Frame, OsContext, Request,
    Stacktrace, User, Values,
};

/// SC-005's sample customer data. The path samples are the user name in `SAMPLE_PATH`; the folders below it
/// (`AppData`, `Documents`) are not customer data and stay.
const SAMPLES: [&str; 6] = [
    "Sample Person",
    "+1-555-0100",
    "12 Sample Street",
    "sample-user",
    "sample-password",
    "1234.56",
];

const SAMPLE_PATH: &str = "C:\\Users\\Sample Person\\AppData\\Roaming\\Documents\\app.db";

fn text() -> String {
    format!(
        "Sample Person +1-555-0100 12 Sample Street sample-user sample-password 1234.56 {SAMPLE_PATH}"
    )
}

fn dirty_event() -> Event<'static> {
    let sample = text();
    let mut tags = BTreeMap::new();
    tags.insert("error_code".to_owned(), "DATABASE".to_owned());
    tags.insert("customer".to_owned(), sample.clone());

    let mut extra = BTreeMap::new();
    extra.insert(
        "amount".to_owned(),
        sentry::protocol::Value::from(sample.clone()),
    );

    let mut contexts = BTreeMap::new();
    contexts.insert(
        "os".to_owned(),
        Context::Os(Box::new(OsContext {
            name: Some("Windows".to_owned()),
            version: Some("10.0.19045".to_owned()),
            kernel_version: Some(sample.clone()),
            build: Some(sample.clone()),
            ..Default::default()
        })),
    );
    contexts.insert(
        "device".to_owned(),
        Context::Device(Box::new(DeviceContext {
            name: Some(sample.clone()),
            model: Some(sample.clone()),
            ..Default::default()
        })),
    );

    Event {
        message: Some(sample.clone()),
        release: Some("3.0.0".into()),
        environment: Some("production".into()),
        server_name: Some(sample.clone().into()),
        user: Some(User {
            username: Some("sample-user".to_owned()),
            email: Some("Sample Person".to_owned()),
            ip_address: None,
            ..Default::default()
        }),
        request: Some(Request {
            url: None,
            data: Some(sample.clone()),
            query_string: Some(sample.clone()),
            ..Default::default()
        }),
        breadcrumbs: Values::from(vec![Breadcrumb {
            message: Some(sample.clone()),
            ..Default::default()
        }]),
        tags,
        extra,
        contexts,
        modules: BTreeMap::from([("sample-user".to_owned(), "1".to_owned())]),
        fingerprint: vec![sample.clone().into()].into(),
        transaction: Some(sample.clone()),
        culprit: Some(sample.clone()),
        logger: Some(sample.clone()),
        sdk: Some(std::borrow::Cow::Owned(ClientSdkInfo {
            name: sample.clone(),
            version: "1".to_owned(),
            integrations: vec![],
            packages: vec![],
        })),
        exception: Values::from(vec![Exception {
            ty: "DATABASE".to_owned(),
            value: Some(sample.clone()),
            module: Some(sample.clone()),
            stacktrace: Some(Stacktrace {
                frames: vec![Frame {
                    function: Some("inventory_management::sales::create".to_owned()),
                    module: Some("inventory_management::sales".to_owned()),
                    filename: Some(SAMPLE_PATH.to_owned()),
                    abs_path: Some(SAMPLE_PATH.to_owned()),
                    lineno: Some(42),
                    context_line: Some(sample.clone()),
                    vars: BTreeMap::from([(
                        "customer".to_owned(),
                        sentry::protocol::Value::from(sample.clone()),
                    )]),
                    in_app: Some(true),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }]),
        ..Default::default()
    }
}

#[test]
fn only_database_internal_and_busy_errors_are_reported() {
    fn expected_reported(code: ErrorCode) -> bool {
        // Exhaustive on purpose: a new error code must be classified here and in `is_reported`.
        match code {
            ErrorCode::Database | ErrorCode::Internal | ErrorCode::DbBusy => true,
            ErrorCode::PhoneConflict
            | ErrorCode::CustomerHasSales
            | ErrorCode::ProviderHasPurchases
            | ErrorCode::ProviderNotInInventory
            | ErrorCode::CustomerNotInInventory
            | ErrorCode::SaleNotInInventory
            | ErrorCode::PurchaseNotInInventory
            | ErrorCode::PurchaseStockSold
            | ErrorCode::InsufficientStock
            | ErrorCode::ProductNotInInventory
            | ErrorCode::BatchInUse
            | ErrorCode::UsernameTaken
            | ErrorCode::LastAdminDemote
            | ErrorCode::LastAdminDelete
            | ErrorCode::LastInventory
            | ErrorCode::UserHasRecords
            | ErrorCode::NotFound
            | ErrorCode::NotImplemented
            | ErrorCode::InvalidDashboardSetting
            | ErrorCode::NotSupported
            | ErrorCode::NotAdmin
            | ErrorCode::BackupPasswordTooShort
            | ErrorCode::BackupWrongPassword
            | ErrorCode::BackupDamaged
            | ErrorCode::BackupTooNew
            | ErrorCode::BackupWriteFailed
            | ErrorCode::RestoreFailed
            | ErrorCode::ProductInUse
            | ErrorCode::PaidExceedsTotal
            | ErrorCode::PaidBelowZero
            | ErrorCode::InvalidPaymentAmount
            | ErrorCode::IssueNotAcknowledgeable
            | ErrorCode::SignInBlocked
            | ErrorCode::ChangeTooLarge => false,
        }
    }

    for code in [
        ErrorCode::PhoneConflict,
        ErrorCode::CustomerHasSales,
        ErrorCode::ProviderHasPurchases,
        ErrorCode::ProviderNotInInventory,
        ErrorCode::CustomerNotInInventory,
        ErrorCode::SaleNotInInventory,
        ErrorCode::PurchaseNotInInventory,
        ErrorCode::PurchaseStockSold,
        ErrorCode::InsufficientStock,
        ErrorCode::ProductNotInInventory,
        ErrorCode::BatchInUse,
        ErrorCode::UsernameTaken,
        ErrorCode::LastAdminDemote,
        ErrorCode::LastAdminDelete,
        ErrorCode::LastInventory,
        ErrorCode::UserHasRecords,
        ErrorCode::NotFound,
        ErrorCode::NotImplemented,
        ErrorCode::DbBusy,
        ErrorCode::Database,
        ErrorCode::InvalidDashboardSetting,
        ErrorCode::NotSupported,
        ErrorCode::NotAdmin,
        ErrorCode::BackupPasswordTooShort,
        ErrorCode::BackupWrongPassword,
        ErrorCode::BackupDamaged,
        ErrorCode::BackupTooNew,
        ErrorCode::BackupWriteFailed,
        ErrorCode::RestoreFailed,
        ErrorCode::ProductInUse,
        ErrorCode::PaidExceedsTotal,
        ErrorCode::PaidBelowZero,
        ErrorCode::InvalidPaymentAmount,
        ErrorCode::IssueNotAcknowledgeable,
        ErrorCode::SignInBlocked,
        ErrorCode::ChangeTooLarge,
        ErrorCode::Internal,
    ] {
        assert_eq!(code.is_reported(), expected_reported(code), "{code:?}");
        assert_eq!(
            should_capture(&AppError::new(code)),
            expected_reported(code)
        );
    }
}

#[test]
fn scrubbed_event_has_none_of_the_sample_customer_data() {
    let scrubbed = scrub_event(dirty_event()).expect("event is kept");
    let json = serde_json::to_string(&scrubbed).expect("event serializes");

    for sample in SAMPLES {
        assert!(!json.contains(sample), "{sample:?} leaked into {json}");
    }
}

#[test]
fn scrubbed_event_keeps_what_the_maintainer_needs() {
    let scrubbed = scrub_event(dirty_event()).expect("event is kept");

    assert_eq!(scrubbed.release.as_deref(), Some("3.0.0"));
    assert_eq!(scrubbed.environment.as_deref(), Some("production"));
    assert_eq!(
        scrubbed.tags.get("error_code").map(String::as_str),
        Some("DATABASE")
    );
    assert_eq!(scrubbed.tags.len(), 1);
    match scrubbed.contexts.get("os") {
        Some(Context::Os(os)) => {
            assert_eq!(os.name.as_deref(), Some("Windows"));
            assert_eq!(os.version.as_deref(), Some("10.0.19045"));
        }
        other => panic!("os context missing: {other:?}"),
    }
    assert_eq!(scrubbed.contexts.len(), 1);

    let exception = scrubbed.exception.values.first().expect("one exception");
    assert_eq!(exception.ty, "DATABASE");
    assert_eq!(exception.value.as_deref(), Some("Unexpected error"));
    let frame = exception
        .stacktrace
        .as_ref()
        .and_then(|trace| trace.frames.first())
        .expect("one frame");
    assert_eq!(
        frame.function.as_deref(),
        Some("inventory_management::sales::create")
    );
    assert_eq!(frame.lineno, Some(42));
    assert_eq!(frame.in_app, Some(true));
    assert_eq!(
        frame.filename.as_deref(),
        Some("C:\\Users\\<user>\\AppData\\Roaming\\Documents\\app.db")
    );
    assert!(frame.abs_path.is_none());
    assert!(frame.vars.is_empty());
    assert!(frame.context_line.is_none());

    assert!(scrubbed.message.is_none());
    assert!(scrubbed.user.is_none());
    assert!(scrubbed.request.is_none());
    assert!(scrubbed.breadcrumbs.values.is_empty());
    assert!(scrubbed.extra.is_empty());
    assert!(scrubbed.server_name.is_none());
}

#[test]
fn user_profile_paths_lose_the_windows_user_name() {
    assert_eq!(
        rewrite_user_path("C:\\Users\\Sample Person\\.cargo\\registry\\x.rs"),
        "C:\\Users\\<user>\\.cargo\\registry\\x.rs"
    );
    assert_eq!(
        rewrite_user_path("c:\\users\\sample-user\\app.db"),
        "C:\\Users\\<user>\\app.db"
    );
    assert_eq!(
        rewrite_user_path("/Users/sample-user/project/src/lib.rs"),
        "/Users/<user>/project/src/lib.rs"
    );
    assert_eq!(rewrite_user_path("src/lib.rs"), "src/lib.rs");
}

#[test]
fn reporting_is_off_without_an_address_or_outside_release_builds() {
    assert!(init_with(None, true).is_none());
    assert!(init_with(Some(""), true).is_none());
    assert!(init_with(Some("   "), true).is_none());
    assert!(init_with(Some("https://public@example.invalid/1"), false).is_none());
}

#[test]
fn reporting_starts_with_an_address_in_a_release_build() {
    assert!(init_with(Some("https://public@example.invalid/1"), true).is_some());
}
