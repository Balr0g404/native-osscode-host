//! Status bar items and progress, from their wire form to the editor's.

use native_osscode_api::status::{Progress, ProgressLocation, StatusItem};
use native_osscode_protocol::{WireProgress, WireStatusItem};

use crate::{decoration, language};

pub(crate) fn item(wire: WireStatusItem) -> StatusItem {
    StatusItem {
        text: wire.text,
        name: wire.name,
        tooltip: wire.tooltip.as_ref().map(language::markup),
        color: decoration::color(&wire.color),
        background: wire.background,
        command: wire.command,
        left: wire.left,
        priority: wire.priority,
    }
}

pub(crate) fn progress(wire: WireProgress) -> Progress {
    let percentage = |value: Option<f64>| value.map(|value| value.clamp(0.0, 100.0));
    match wire {
        WireProgress::Begin {
            title,
            location,
            view,
            cancellable,
            message,
            percentage: done,
        } => Progress::Begin {
            title,
            location: match (location.as_str(), view) {
                (_, Some(view)) => ProgressLocation::View(view),
                ("notification", _) => ProgressLocation::Notification,
                ("source_control", _) => ProgressLocation::SourceControl,
                _ => ProgressLocation::Window,
            },
            cancellable,
            message,
            percentage: percentage(done),
        },
        WireProgress::Report {
            message,
            percentage: done,
        } => Progress::Report {
            message,
            percentage: percentage(done),
        },
        WireProgress::End => Progress::End,
    }
}
