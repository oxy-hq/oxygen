//! Inbound mail's counters. The names and labels are fixed: alert rules in the
//! infrastructure repo query them as `oxy_mail_in_messages_total` and
//! `oxy_mail_in_reader_batches_total`.

use opentelemetry::metrics::{Counter, Meter};

pub struct MailInInstruments {
    /// `oxy.mail_in.messages` — inbound emails by outcome and reason.
    pub messages: Counter<u64>,
    /// `oxy.mail_in.reader.batches` — queue messages and failed polls, by how
    /// each ended.
    pub reader: Counter<u64>,
}

impl MailInInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            messages: meter
                .u64_counter("oxy.mail_in.messages")
                .with_description(
                    "Emails addressed to custom apps, by outcome and reason; one per recipient. \
                     Test deliveries are not counted.",
                )
                .with_unit("{message}")
                .build(),
            reader: meter
                .u64_counter("oxy.mail_in.reader.batches")
                .with_description(
                    "Receiving-queue messages the mail reader handled, kept or panicked on, and \
                     polls that failed.",
                )
                .with_unit("{message}")
                .build(),
        }
    }
}
