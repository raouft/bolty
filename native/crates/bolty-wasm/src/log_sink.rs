//! Hands each log line to the host as plain text, so dev builds can write the engine's logs to a file.

use std::cell::RefCell;
use std::fmt::{Debug, Write};

use js_sys::Function;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use wasm_bindgen::JsValue;

thread_local! {
    static SINK: RefCell<Option<Function>> = const { RefCell::new(None) };
}

pub fn set(sink: Option<Function>) {
    SINK.with(|s| *s.borrow_mut() = sink);
}

pub struct SinkLayer;

struct Line(String);

impl Visit for Line {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => write!(self.0, " {value}"),
            name => write!(self.0, " {name}={value}"),
        }
        .ok();
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        match field.name() {
            "message" => write!(self.0, " {value:?}"),
            name => write!(self.0, " {name}={value:?}"),
        }
        .ok();
    }
}

impl<S: Subscriber> Layer<S> for SinkLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        // Cloned out so the host can swap the sink from inside a call.
        let Some(sink) = SINK.with(|s| s.borrow().clone()) else {
            return;
        };
        let meta = event.metadata();
        let mut line = Line(format!("{} {}", meta.level(), meta.target()));
        event.record(&mut line);
        let _ = sink.call1(&JsValue::NULL, &JsValue::from_str(&line.0));
    }
}
