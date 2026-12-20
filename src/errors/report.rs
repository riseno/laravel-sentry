use sentry::protocol::{Event, Exception, Frame, Mechanism, Stacktrace};
use sentry::{Hub, Level};

/// Sends an error that Laravel's error handler reports to the current scope's Sentry client.
/// Laravel only reports server errors whose type isn't ignored, so `404`s and failed validation
/// never get here.
pub(crate) fn report(error: &laravel::Error) {
    Hub::current().capture_event(event(error));
}

/// The event for an error: its causes, innermost first, then the error itself. A caught panic is
/// the panic.
fn event(error: &laravel::Error) -> Event<'static> {
    // The error's own message, without the causes that its `Display` adds.
    let message = error
        .chain()
        .next()
        .map(ToString::to_string)
        .unwrap_or_default();
    if error.type_name().ends_with("errors::panic::Panic") {
        return caught_panic(&message);
    }

    let mut exception: Vec<Exception> = error
        .chain()
        .skip(1)
        .map(|cause| Exception {
            ty: sentry::parse_type_from_debug(&format!("{cause:?}")).to_owned(),
            value: Some(cause.to_string()),
            ..Exception::default()
        })
        .collect();
    exception.reverse();
    exception.push(Exception {
        ty: error.type_name().to_owned(),
        value: Some(message),
        stacktrace: stacktrace(error),
        ..Exception::default()
    });

    Event {
        exception: exception.into(),
        level: Level::Error,
        ..Event::default()
    }
}

/// The error's backtrace when `RUST_BACKTRACE` asked for one, or else its frames (the whole stack
/// when Laravel captured it, otherwise the place where it became a Laravel error).
fn stacktrace(error: &laravel::Error) -> Option<Stacktrace> {
    if let Some(backtrace) = error.backtrace() {
        return sentry::integrations::backtrace::parse_stacktrace(&backtrace.to_string());
    }
    let mut frames: Vec<_> = error
        .frames()
        .into_iter()
        .map(|frame| Frame {
            function: frame.function,
            filename: frame.file,
            lineno: frame.line.map(Into::into),
            colno: frame.column.map(Into::into),
            in_app: Some(frame.in_app),
            ..Frame::default()
        })
        .collect();
    // Laravel lists the most recent call first; Sentry wants it last.
    frames.reverse();

    (!frames.is_empty()).then(|| Stacktrace {
        frames,
        ..Stacktrace::default()
    })
}

/// A panic Laravel caught, from its message: `panic at src/reports.rs:42:9: the disk is full`.
fn caught_panic(message: &str) -> Event<'static> {
    match message
        .strip_prefix("panic at ")
        .and_then(|rest| rest.split_once(": "))
    {
        Some((location, value)) => panic(value, place(location)),
        None => panic(message.strip_prefix("panic: ").unwrap_or(message), None),
    }
}

/// The place in `file:line:column`.
fn place(location: &str) -> Option<Stacktrace> {
    let mut parts = location.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;

    Some(at(parts.next()?, line, column))
}

/// The event for a panic: fatal, and not handled by the application.
pub(crate) fn panic(message: &str, place: Option<Stacktrace>) -> Event<'static> {
    let exception = Exception {
        ty: "panic".to_owned(),
        value: Some(message.to_owned()),
        stacktrace: place,
        mechanism: Some(Mechanism {
            ty: "panic".to_owned(),
            handled: Some(false),
            ..Mechanism::default()
        }),
        ..Exception::default()
    };

    Event {
        exception: vec![exception].into(),
        level: Level::Fatal,
        ..Event::default()
    }
}

/// A stack trace of one frame, the place in your code where something happened.
pub(crate) fn at(file: &str, line: u32, column: u32) -> Stacktrace {
    Stacktrace {
        frames: vec![Frame {
            filename: Some(file.to_owned()),
            lineno: Some(line.into()),
            colno: Some(column.into()),
            in_app: Some(true),
            ..Frame::default()
        }],
        ..Stacktrace::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Declined;

    impl std::fmt::Display for Declined {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("The card was declined")
        }
    }

    impl std::error::Error for Declined {}

    #[test]
    fn an_error_is_its_type_and_message_where_it_happened() {
        let error = laravel::Error::from(Declined);
        let event = event(&error);

        assert_eq!(event.level, Level::Error);
        let exception = event.exception.last().unwrap();
        assert!(exception.ty.ends_with("Declined"), "{}", exception.ty);
        assert_eq!(exception.value.as_deref(), Some("The card was declined"));
        let frame = &exception.stacktrace.as_ref().unwrap().frames[0];
        assert!(frame.filename.as_deref().unwrap().ends_with("report.rs"));
    }

    #[test]
    fn context_comes_last_and_causes_first() {
        let error = laravel::Error::from(Declined).context("the order can't be paid");
        let event = event(&error);

        let values: Vec<_> = event
            .exception
            .iter()
            .map(|exception| exception.value.as_deref().unwrap())
            .collect();
        assert_eq!(values, ["The card was declined", "the order can't be paid"]);
    }

    #[test]
    fn a_caught_panic_is_fatal_and_unhandled_where_it_panicked() {
        let event = caught_panic("panic at src/http/handlers/reports.rs:42:9: the disk is full");

        assert_eq!(event.level, Level::Fatal);
        let exception = event.exception.last().unwrap();
        assert_eq!(exception.value.as_deref(), Some("the disk is full"));
        assert_eq!(exception.mechanism.as_ref().unwrap().handled, Some(false));
        let frame = &exception.stacktrace.as_ref().unwrap().frames[0];
        assert_eq!(
            frame.filename.as_deref(),
            Some("src/http/handlers/reports.rs")
        );
        assert_eq!((frame.lineno, frame.colno), (Some(42), Some(9)));

        let unlocated = caught_panic("panic: it panicked");
        let exception = unlocated.exception.last().unwrap();
        assert_eq!(exception.value.as_deref(), Some("it panicked"));
        assert!(exception.stacktrace.is_none());
    }
}
