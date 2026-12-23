//! Who may send, and what a message's verdicts earn it (§4 step 4): pure, so
//! the table below is the whole contract.
//!
//! Order matters, worst first: a virus is dropped (never held: nothing about
//! an infected message is worth a person's time or the store's space); then
//! spam, then who it is from: one sender, vouched for by DMARC, whom the app
//! takes mail from. The first that applies names the hold.
//!
//! **The From header alone is never believed.** DMARC passes only when SPF or
//! DKIM passed *for the From header's own domain*, so a member or a listed
//! sender is recognised only when that domain vouched for the message. Mail
//! forwarded by a mailbox rule keeps its From and loses SPF, and passes on
//! the original sender's DKIM signature or is held.

use oxy_custom_apps_runtime::mail_intake::{DropReason, HoldReason, Verdict, Verdicts};

/// What the intake does with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Deliver,
    Hold(HoldReason),
    Drop(DropReason),
}

/// Who a message says it is from, as the policy reads it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sender<'a> {
    /// The From address, lower-case.
    pub from: Option<&'a str>,
    /// The message names more than one: which one DMARC vouched for is not
    /// known, so none is believed.
    pub ambiguous: bool,
    /// Whether `from` is an org member's email (the I/O layer looks it up).
    pub is_member: bool,
}

/// Decide a message's fate. `allow_from` is the function's `mail.allowFrom` and
/// the senders a person added, lower-case.
pub(crate) fn decide(verdicts: &Verdicts, sender: Sender<'_>, allow_from: &[String]) -> Decision {
    if verdicts.virus == Verdict::Fail {
        return Decision::Drop(DropReason::Virus);
    }
    if verdicts.spam == Verdict::Fail {
        return Decision::Hold(HoldReason::Spam);
    }
    if sender.ambiguous {
        return Decision::Hold(HoldReason::AmbiguousSender);
    }
    if !matches!(verdicts.dmarc, Verdict::Pass | Verdict::NotChecked) {
        return Decision::Hold(HoldReason::Dmarc);
    }
    match sender.from {
        Some(_) if sender.is_member => Decision::Deliver,
        // A listed outsider's files are taken only once they were scanned.
        Some(from) if sender_matches(from, allow_from) => match verdicts.virus {
            Verdict::Gray => Decision::Hold(HoldReason::NotScanned),
            _ => Decision::Deliver,
        },
        _ => Decision::Hold(HoldReason::SenderNotAllowed),
    }
}

/// Whether `from` is matched by an `allowFrom` entry: the exact address, or
/// `*@domain` for its domain, compared lower-case.
pub(crate) fn sender_matches(from: &str, allow_from: &[String]) -> bool {
    let from = from.trim().to_lowercase();
    let Some((_, domain)) = from.rsplit_once('@') else {
        return false;
    };
    allow_from.iter().any(|pattern| {
        let pattern = pattern.trim().to_lowercase();
        match pattern.strip_prefix("*@") {
            Some(allowed) => allowed == domain,
            None => pattern == from,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Verdict::{Fail, Gray, NotChecked, Pass};
    use proptest::prelude::*;

    fn verdicts(spam: Verdict, dmarc: Verdict, virus: Verdict) -> Verdicts {
        Verdicts {
            spf: Pass,
            dkim: Pass,
            dmarc,
            spam,
            virus,
        }
    }

    fn list(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|s| s.to_string()).collect()
    }

    /// (spam, dmarc, virus, from, member, allowFrom) -> decision.
    #[test]
    fn the_policy_table() {
        use Decision::*;
        use DropReason::Virus;
        use HoldReason::*;
        let cases: Vec<(Verdicts, Option<&str>, bool, Vec<String>, Decision, &str)> = vec![
            (
                verdicts(Pass, Pass, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Deliver,
                "a member, all pass",
            ),
            (
                verdicts(NotChecked, NotChecked, NotChecked),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Deliver,
                "a test delivery checks nothing",
            ),
            (
                verdicts(Gray, Pass, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Deliver,
                "gray spam is delivered",
            ),
            (
                verdicts(Pass, Pass, Fail),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Drop(Virus),
                "a virus is dropped",
            ),
            (
                verdicts(Fail, Pass, Fail),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Drop(Virus),
                "a virus beats spam",
            ),
            (
                verdicts(Pass, Pass, Gray),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Deliver,
                "a gray virus verdict is not a virus",
            ),
            (
                verdicts(Pass, Pass, Gray),
                Some("x@costco.com"),
                false,
                list(&["*@costco.com"]),
                Hold(NotScanned),
                "an outsider's mail is taken only once it was scanned",
            ),
            (
                verdicts(Fail, Pass, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Hold(Spam),
                "spam is held",
            ),
            (
                verdicts(Pass, Fail, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Hold(Dmarc),
                "dmarc fail is held",
            ),
            (
                verdicts(Pass, Gray, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Hold(Dmarc),
                "dmarc gray is held",
            ),
            (
                verdicts(Fail, Fail, Pass),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Hold(Spam),
                "spam names the hold first",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("x@costco.com"),
                false,
                list(&["*@costco.com"]),
                Deliver,
                "a listed domain",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("X@COSTCO.com"),
                false,
                list(&["*@Costco.com"]),
                Deliver,
                "case never matters",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("ap@v.example"),
                false,
                list(&["ap@v.example"]),
                Deliver,
                "a listed address",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("other@v.example"),
                false,
                list(&["ap@v.example"]),
                Hold(SenderNotAllowed),
                "another address at a listed one's domain",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("x@sub.costco.com"),
                false,
                list(&["*@costco.com"]),
                Hold(SenderNotAllowed),
                "a subdomain is not the domain",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("x@evilcostco.com"),
                false,
                list(&["*@costco.com"]),
                Hold(SenderNotAllowed),
                "a longer domain is not the domain",
            ),
            (
                verdicts(Pass, Pass, Pass),
                Some("x@costco.com"),
                false,
                list(&[]),
                Hold(SenderNotAllowed),
                "a stranger, no list",
            ),
            (
                verdicts(Pass, Pass, Pass),
                None,
                false,
                list(&["*@costco.com"]),
                Hold(SenderNotAllowed),
                "no sender at all",
            ),
            (
                verdicts(Pass, Pass, Pass),
                None,
                true,
                list(&[]),
                Hold(SenderNotAllowed),
                "a member cannot be matched without an address",
            ),
        ];
        for (v, from, member, allow, expected, why) in cases {
            let sender = Sender {
                from,
                ambiguous: false,
                is_member: member,
            };
            assert_eq!(decide(&v, sender, &allow), expected, "{why}");
        }
    }

    #[test]
    fn a_message_with_two_senders_is_held_whoever_they_are() {
        let sender = Sender {
            from: Some("ana@oxy.tech"),
            ambiguous: true,
            is_member: true,
        };
        assert_eq!(
            decide(
                &verdicts(Pass, Pass, Pass),
                sender,
                &list(&["ana@oxy.tech"])
            ),
            Decision::Hold(HoldReason::AmbiguousSender)
        );
    }

    fn any_verdict() -> impl Strategy<Value = Verdict> {
        prop_oneof![Just(Pass), Just(Fail), Just(Gray), Just(NotChecked)]
    }

    proptest! {
        /// Whatever else a message has going for it, a From header nobody
        /// vouched for never starts a function: not a member's, not a listed
        /// one's, and not with SPF and DKIM passing for some other domain.
        #[test]
        fn nothing_is_delivered_without_one_vouched_for_sender(
            (spf, dkim, dmarc) in (any_verdict(), any_verdict(), any_verdict()),
            (spam, virus) in (any_verdict(), any_verdict()),
            (ambiguous, is_member) in any::<(bool, bool)>(),
        ) {
            let v = Verdicts { spf, dkim, dmarc, spam, virus };
            let sender = Sender { from: Some("x@costco.com"), ambiguous, is_member };
            if decide(&v, sender, &list(&["*@costco.com"])) == Decision::Deliver {
                prop_assert!(matches!(dmarc, Pass | NotChecked));
                prop_assert!(!ambiguous && spam != Fail && virus != Fail);
            }
        }
    }

    #[test]
    fn a_sender_matches_by_address_or_domain() {
        let allow = list(&["ap@v.example", "*@costco.com"]);
        assert!(sender_matches("ap@v.example", &allow));
        assert!(sender_matches("AP@V.example", &allow));
        assert!(sender_matches("any@costco.com", &allow));
        assert!(!sender_matches("any@costco.com.evil.test", &allow));
        assert!(!sender_matches("costco.com", &allow));
        assert!(!sender_matches("", &allow));
    }
}
