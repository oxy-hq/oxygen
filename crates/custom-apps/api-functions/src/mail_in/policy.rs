//! Who may send, and what a message's verdicts earn it (§4 step 4): pure, so
//! the table below is the whole contract.
//!
//! Order matters, worst first: a virus is dropped (never held: nothing about
//! an infected message is worth a person's time or the store's space); then
//! spam, then DMARC, then the sender. The first that applies names the hold.

use oxy_custom_apps_runtime::mail_intake::{HoldReason, Verdict, Verdicts};

/// What the intake does with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Deliver,
    Hold(HoldReason),
    Drop,
}

/// Decide a message's fate. `sender_is_member` is whether the From address is
/// an org member's email (the I/O layer looks it up); `allow_from` is the
/// function's `mail.allowFrom` and the senders a person added, lower-case.
pub(crate) fn decide(
    verdicts: &Verdicts,
    from: Option<&str>,
    sender_is_member: bool,
    allow_from: &[String],
) -> Decision {
    if verdicts.virus == Verdict::Fail {
        return Decision::Drop;
    }
    if verdicts.spam == Verdict::Fail {
        return Decision::Hold(HoldReason::Spam);
    }
    if !matches!(verdicts.dmarc, Verdict::Pass | Verdict::NotChecked) {
        return Decision::Hold(HoldReason::Dmarc);
    }
    match from {
        Some(from) if sender_is_member || sender_matches(from, allow_from) => Decision::Deliver,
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
                Drop,
                "a virus is dropped",
            ),
            (
                verdicts(Fail, Pass, Fail),
                Some("ana@oxy.tech"),
                true,
                list(&[]),
                Drop,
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
            assert_eq!(decide(&v, from, member, &allow), expected, "{why}");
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
