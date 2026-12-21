//! Macro forms used by the HTML, XML and UTF-8 libraries pinned by MuseBench.
#![forbid(unsafe_code)]

/// Take the successful value, or return the caller's fallback on empty input.
#[macro_export]
macro_rules! unwrap_or_return {
    ($input:expr $(,)?) => {
        $crate::unwrap_or_return!($input, ())
    };
    ($input:expr, $fallback:expr $(,)?) => {{
        let ::std::option::Option::Some(value) = $input else {
            return $fallback;
        };
        value
    }};
}

/// Construct an owned diagnostic only when the parser requests exact errors.
#[macro_export]
macro_rules! format_if {
    ($exact:expr, $brief:expr, $($detail:tt)+) => {
        if $exact {
            ::std::borrow::Cow::Owned(::std::format!($($detail)+))
        } else {
            ::std::borrow::Cow::Borrowed($brief)
        }
    };
}

/// Preserve the expression fragment expected by html5ever's tree builder.
#[doc(hidden)]
#[macro_export]
macro_rules! _tt_as_expr_hack {
    ($expression:expr) => {
        $expression
    };
}

/// Define a named equality test in the parser's own test module.
#[macro_export]
macro_rules! test_eq {
    ($name:ident, $actual:expr, $expected:expr $(,)?) => {
        #[test]
        fn $name() {
            ::std::assert_eq!($actual, $expected);
        }
    };
}
