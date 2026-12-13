//! Error reporting without customer data (spec 007, US6, research R8).
//!
//! Every event is rebuilt from an allowlist before it leaves the machine: it keeps the release, the
//! operating system name and version, the `error_code` tag, the exception type and the stack frames, and
//! nothing else. Reporting is off in development builds and when no address was compiled in.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use sentry::protocol::{Context, Event, Exception, Frame, Level, OsContext, Stacktrace, Values};
use sentry::{ClientInitGuard, ClientOptions};

use crate::error::AppError;

/// Replaces every exception message: a message can carry customer data (a panic prints its arguments).
const FIXED_EXCEPTION_VALUE: &str = "Unexpected error";
const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// Starts reporting. The address comes from the build environment (`SENTRY_DSN`), never from a file in
/// the repository (FR-024). Keep the returned guard alive for the life of the app.
pub fn init() -> Option<ClientInitGuard> {
    // Spec 009 research R1: reporting is off on phones in this spec, which use no network.
    init_with(
        option_env!("SENTRY_DSN"),
        !cfg!(debug_assertions) && !cfg!(mobile),
    )
}

/// `init` with its inputs given, so tests can check when reporting is off.
pub fn init_with(dsn: Option<&str>, enabled: bool) -> Option<ClientInitGuard> {
    let dsn = dsn.map(str::trim).filter(|dsn| !dsn.is_empty())?;
    if !enabled {
        return None;
    }
    let mut options = ClientOptions::default();
    options.dsn = Some(dsn.parse().ok()?);
    options.release = Some(Cow::Borrowed(env!("CARGO_PKG_VERSION")));
    options.environment = Some(Cow::Borrowed("production"));
    options.send_default_pii = false;
    options.max_breadcrumbs = 0;
    options.attach_stacktrace = false;
    options.before_send = Some(Arc::new(scrub_event));
    options.before_breadcrumb = Some(Arc::new(|_| None));
    Some(sentry::init(options))
}

/// Rebuilds an event from the allowlist. Anything not copied here is dropped (SC-005).
pub fn scrub_event(event: Event<'static>) -> Option<Event<'static>> {
    let mut contexts = BTreeMap::new();
    if let Some(Context::Os(os)) = event.contexts.get("os") {
        contexts.insert(
            "os".to_owned(),
            Context::Os(Box::new(OsContext {
                name: os.name.clone(),
                version: os.version.clone(),
                ..Default::default()
            })),
        );
    }

    let mut tags = BTreeMap::new();
    if let Some(code) = event.tags.get("error_code") {
        tags.insert("error_code".to_owned(), code.clone());
    }

    let exceptions = event
        .exception
        .values
        .into_iter()
        .map(|exception| Exception {
            ty: exception.ty,
            value: Some(FIXED_EXCEPTION_VALUE.to_owned()),
            stacktrace: exception.stacktrace.map(scrub_stacktrace),
            ..Default::default()
        })
        .collect::<Vec<_>>();

    Some(Event {
        event_id: event.event_id,
        timestamp: event.timestamp,
        level: event.level,
        platform: event.platform,
        release: event.release,
        environment: event.environment,
        contexts,
        tags,
        exception: Values::from(exceptions),
        ..Default::default()
    })
}

fn scrub_stacktrace(trace: Stacktrace) -> Stacktrace {
    Stacktrace {
        frames: trace
            .frames
            .into_iter()
            .map(|frame| Frame {
                function: frame.function,
                module: frame.module,
                filename: frame.filename.map(|path| rewrite_user_path(&path)),
                lineno: frame.lineno,
                in_app: frame.in_app,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

/// Replaces the user name in a profile path: `C:\Users\Sample Person\x` becomes `C:\Users\<user>\x`.
pub fn rewrite_user_path(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut rewritten = String::with_capacity(path.len());
    let mut index = 0;
    while index < chars.len() {
        if let Some((replacement, consumed)) = user_prefix(&chars[index..]) {
            rewritten.push_str(&replacement);
            index += consumed;
        } else {
            rewritten.push(chars[index]);
            index += 1;
        }
    }
    rewritten
}

/// Matches `X:\Users\<name>`, `/Users/<name>` or `/home/<name>` at the start of `chars`. Returns the
/// replacement and how many characters it covers.
fn user_prefix(chars: &[char]) -> Option<(String, usize)> {
    let is_separator = |c: char| c == '\\' || c == '/';
    let word_at = |from: usize, word: &str| {
        let length = word.chars().count();
        chars.get(from..from + length).is_some_and(|slice| {
            slice
                .iter()
                .zip(word.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        })
    };
    let name_end = |from: usize| {
        let length = chars[from..]
            .iter()
            .take_while(|c| !is_separator(**c))
            .count();
        (length > 0).then_some(from + length)
    };

    // C:\Users\<name>
    if chars.len() > 9
        && chars[0].is_ascii_alphabetic()
        && chars[1] == ':'
        && is_separator(chars[2])
        && word_at(3, "users")
        && is_separator(chars[8])
    {
        let end = name_end(9)?;
        return Some((
            format!("{}:\\Users\\<user>", chars[0].to_ascii_uppercase()),
            end,
        ));
    }
    // /Users/<name> and /home/<name>
    for (prefix, label) in [("/Users/", "/Users/<user>"), ("/home/", "/home/<user>")] {
        let length = prefix.chars().count();
        if chars
            .get(..length)
            .is_some_and(|slice| slice.iter().copied().eq(prefix.chars()))
        {
            let end = name_end(length)?;
            return Some((label.to_owned(), end));
        }
    }
    None
}

/// Whether an error is sent: only the codes that mean something broke (FR-023).
pub fn should_capture(error: &AppError) -> bool {
    error.code.is_reported()
}

/// Reports an unexpected backend error, with its code and nothing else (FR-021, FR-022).
pub fn capture_app_error(error: &AppError) {
    if !should_capture(error) {
        return;
    }
    let code = serde_json::to_value(error.code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "UNKNOWN".to_owned());
    capture_code(&code);
}

/// Reports a fixed failure code, for example a startup failure such as `DB_OPEN_FAILED`.
pub fn capture_code(code: &str) {
    let mut tags = BTreeMap::new();
    tags.insert("error_code".to_owned(), code.to_owned());
    sentry::capture_event(Event {
        level: Level::Error,
        tags,
        exception: Values::from(vec![Exception {
            ty: code.to_owned(),
            value: Some(FIXED_EXCEPTION_VALUE.to_owned()),
            ..Default::default()
        }]),
        ..Default::default()
    });
}

/// Sends what is queued, for at most two seconds, so a report is not lost when the app exits.
pub fn flush() {
    if let Some(client) = sentry::Hub::current().client() {
        client.flush(Some(FLUSH_TIMEOUT));
    }
}

/// Quickstart section 5.1: with the test-only `fault-injection` feature and `INVENTORY_REPORT_TEST` set,
/// raises one backend `Internal` error and one panic that carry SC-005's sample customer data, so the
/// maintainer can check that none of it arrives. Never compiled into a shipped build.
#[cfg(feature = "fault-injection")]
pub fn fire_test_reports() {
    if std::env::var_os("INVENTORY_REPORT_TEST").is_none() {
        return;
    }
    const SAMPLE: &str = "Sample Person +1-555-0100 12 Sample Street sample-user sample-password 1234.56 C:\\Users\\Sample Person\\AppData\\Roaming\\app.db";
    capture_app_error(&AppError::internal(SAMPLE));
    let _ = std::thread::Builder::new()
        .name("report-test-panic".to_owned())
        .spawn(|| {
            #[allow(clippy::panic)]
            {
                panic!("{SAMPLE}");
            }
        })
        .map(|handle| handle.join());
    flush();
}
