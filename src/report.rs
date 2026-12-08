use sentry::protocol::{Event, Exception, Frame, Mechanism, Stacktrace};
use sentry::{Hub, Level};

/// Sends an error that Laravel's error handler reports to the current scope's Sentry client.
/// Laravel only reports server errors whose type isn't ignored, so `404`s and failed validation
/// never get here.
pub(crate) fn report(error: &laravel::Error) {
    Hub::current().capture_event(event(error));
}

/// The event for an error: its causes, innermost first, then the error itself, which a caught
/// panic replaces with the panic.
fn event(error: &laravel::Error) -> Event<'static> {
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

    // The error's own message, without the causes that its `Display` adds.
    let message = error
        .chain()
        .next()
        .map(ToString::to_string)
        .unwrap_or_default();
    let panicked = error.type_name().ends_with("errors::panic::Panic");
    exception.push(if panicked {
        panic(&message)
    } else {
        Exception {
            ty: error.type_name().to_owned(),
            value: Some(message),
            stacktrace: stacktrace(error),
            ..Exception::default()
        }
    });

    Event {
        exception: exception.into(),
        level: if panicked { Level::Fatal } else { Level::Error },
        ..Event::default()
    }
}

/// The error's backtrace when `RUST_BACKTRACE` asked for one, or else the place where it became a
/// Laravel error.
fn stacktrace(error: &laravel::Error) -> Option<Stacktrace> {
    if let Some(backtrace) = error.backtrace() {
        return sentry::integrations::backtrace::parse_stacktrace(&backtrace.to_string());
    }
    let location = error.location()?;

    Some(Stacktrace {
        frames: vec![frame(location.file(), location.line(), location.column())],
        ..Stacktrace::default()
    })
}

/// A caught panic, from its message: `panic at src/reports.rs:42:9: the disk is full`.
fn panic(message: &str) -> Exception {
    let (stacktrace, value) = match message
        .strip_prefix("panic at ")
        .and_then(|rest| rest.split_once(": "))
    {
        Some((location, value)) => (panic_frame(location), value),
        None => (None, message.strip_prefix("panic: ").unwrap_or(message)),
    };

    Exception {
        ty: "panic".to_owned(),
        value: Some(value.to_owned()),
        stacktrace,
        mechanism: Some(Mechanism {
            ty: "panic".to_owned(),
            handled: Some(false),
            ..Mechanism::default()
        }),
        ..Exception::default()
    }
}

fn panic_frame(location: &str) -> Option<Stacktrace> {
    let mut parts = location.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let file = parts.next()?;

    Some(Stacktrace {
        frames: vec![frame(file, line, column)],
        ..Stacktrace::default()
    })
}

fn frame(file: &str, line: u32, column: u32) -> Frame {
    Frame {
        filename: Some(file.to_owned()),
        lineno: Some(line.into()),
        colno: Some(column.into()),
        in_app: Some(true),
        ..Frame::default()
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
    fn a_panic_is_fatal_and_unhandled_where_it_panicked() {
        let exception = panic("panic at src/http/handlers/reports.rs:42:9: the disk is full");

        assert_eq!(exception.value.as_deref(), Some("the disk is full"));
        assert_eq!(exception.mechanism.unwrap().handled, Some(false));
        let frame = &exception.stacktrace.unwrap().frames[0];
        assert_eq!(
            frame.filename.as_deref(),
            Some("src/http/handlers/reports.rs")
        );
        assert_eq!((frame.lineno, frame.colno), (Some(42), Some(9)));

        let unlocated = panic("panic: it panicked");
        assert_eq!(unlocated.value.as_deref(), Some("it panicked"));
        assert!(unlocated.stacktrace.is_none());
    }
}
