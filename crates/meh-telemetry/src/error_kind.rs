use crate::scrub::is_id;
use regex::Regex;
use std::{fmt::Debug, sync::LazyLock};

pub(crate) const KIND: &str = "exception.kind";

static LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)"(?:[^"\\]|\\.)*(?:"|$)|'(?:[^'\\]|\\.)'"#).unwrap());
static SENTENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w[ \t]+\w|\n").unwrap());
static TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][\w:]*(?:$|\(| \{)").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").unwrap());

#[collapse_debuginfo(yes)]
#[macro_export]
macro_rules! report {
    ($error:expr, $($about:tt)+) => {{
        let error = &$error;
        let _kind = $crate::with_error_kind(error);
        ::tracing::error!("exception.message" = %error, $($about)+);
    }};
}

#[must_use]
pub struct ErrorKindGuard(
    #[expect(dead_code, reason = "dropping it forgets the kind")] sentry::ScopeGuard,
);

pub fn with_error_kind(error: &(impl Debug + ?Sized)) -> ErrorKindGuard {
    let kind = kind(&format!("{error:?}"));
    let scope = sentry::Hub::current().push_scope();
    sentry::configure_scope(|scope| scope.set_extra(KIND, kind.into()));
    ErrorKindGuard(scope)
}

pub(crate) fn kind(debug: &str) -> String {
    let told = LITERAL.replace_all(debug, "…");
    if SENTENCE.is_match(&told) || !TYPE.is_match(&told) {
        return String::new();
    }
    WORD.replace_all(&told, |found: &regex::Captures| {
        if is_id(&found[0]) {
            "…".to_owned()
        } else {
            found[0].to_owned()
        }
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[derive(Debug)]
    #[expect(dead_code, reason = "only their names are read")]
    enum Failed {
        Git(String),
        Disk(io::Error),
        Thread { id: Ulid, tries: u8 },
    }

    #[derive(Debug)]
    #[expect(dead_code, reason = "only its name is read")]
    struct Ulid(&'static str);

    fn of(error: &impl Debug) -> String {
        kind(&format!("{error:?}"))
    }

    #[test]
    fn a_kind_is_the_errors_names_without_anything_it_holds() {
        let said = "fatal: \"secret\" isn't\na 'secret' \\ branch";
        assert_eq!(of(&Failed::Git(said.into())), "Git(…)");
        assert_eq!(
            of(&Failed::Disk(io::Error::from_raw_os_error(2))),
            "Disk(Os { code: 2, kind: NotFound, message: … })"
        );
        assert_eq!(
            of(&Failed::Disk(io::Error::other(said))),
            "Disk(Custom { kind: Other, error: … })"
        );
        let id = Ulid("01MA2FSJ5FDC4VP6NG9ENT5CPA");
        assert_eq!(
            of(&Failed::Thread { id, tries: 3 }),
            "Thread { id: Ulid(…), tries: 3 }"
        );
        assert_eq!(kind("Id(01MA2FSJ5FDC4VP6NG9ENT5CPA)"), "Id(…)");
    }

    #[test]
    fn what_is_only_text_has_no_kind() {
        assert_eq!(of(&"fatal: secret"), "");
        assert_eq!(kind("fatal: secret plan exists"), "");
        assert_eq!(kind("fatal: secret"), "");
        assert_eq!(kind("secret\n\nCaused by: that"), "");
        assert_eq!(kind("Git(\"cut off: secret"), "Git(…");
    }
}
