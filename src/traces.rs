use opentelemetry::trace::TraceContextExt;
use sentry::protocol::{Event, TraceContext};

/// Puts the event in the trace Laravel is exporting over OTLP, so Sentry shows it on the trace.
/// It runs as the client's `before_send`, on the thread that captures the event, inside the
/// request's or job's span.
pub(crate) fn link(mut event: Event<'static>) -> Option<Event<'static>> {
    let context = opentelemetry::Context::current();
    let span = context.span();
    let span = span.span_context();
    if span.is_valid() {
        let trace = TraceContext {
            trace_id: span.trace_id().to_bytes().into(),
            span_id: span.span_id().to_bytes().into(),
            ..TraceContext::default()
        };
        event.contexts.insert("trace".to_owned(), trace.into());
    }

    Some(event)
}

#[cfg(test)]
mod tests {
    use opentelemetry::trace::{SpanContext, SpanId, TraceFlags, TraceId, TraceState};

    use super::*;

    #[test]
    fn an_event_joins_the_current_otel_trace() {
        let trace_id = TraceId::from_hex("4bf92f3577b34da6a3ce929d0e0e4736").unwrap();
        let span_id = SpanId::from_hex("00f067aa0ba902b7").unwrap();
        let parent = SpanContext::new(
            trace_id,
            span_id,
            TraceFlags::SAMPLED,
            true,
            TraceState::default(),
        );
        let _attached = opentelemetry::Context::new()
            .with_remote_span_context(parent)
            .attach();

        let event = link(Event::default()).unwrap();

        let Some(sentry::protocol::Context::Trace(trace)) = event.contexts.get("trace") else {
            panic!("no trace context: {:?}", event.contexts);
        };
        assert_eq!(
            trace.trace_id.to_string(),
            "4bf92f3577b34da6a3ce929d0e0e4736"
        );
        assert_eq!(trace.span_id.to_string(), "00f067aa0ba902b7");
    }

    #[test]
    fn an_event_outside_a_trace_is_left_alone() {
        let event = link(Event::default()).unwrap();

        assert!(!event.contexts.contains_key("trace"));
    }
}
