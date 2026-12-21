// Use the Windows system ICU for the canonical ordinary CSV order and the
// original explicit en-US currency format. Older systems can decline this
// path without introducing a mandatory DLL dependency at process startup.
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use std::{
    ffi::{c_char, c_void, CStr},
    ptr::{self, NonNull},
    sync::OnceLock,
};

type Object = *mut c_void;
type Close = unsafe extern "C" fn(Object);
type DefaultLocale = unsafe extern "C" fn() -> *const c_char;
type OpenCollator = unsafe extern "C" fn(*const c_char, *mut i32) -> Object;
type Attr = unsafe extern "C" fn(Object, i32, *mut i32) -> i32;
type Key = unsafe extern "C" fn(Object, *const u16, i32, *mut u8, i32) -> i32;
type OpenNumber =
    unsafe extern "C" fn(i32, *const u16, i32, *const c_char, *mut c_void, *mut i32) -> Object;
type SetCurrency = unsafe extern "C" fn(Object, i32, *const u16, i32, *mut i32);
type NumberAttribute = unsafe extern "C" fn(Object, i32) -> i32;
type NumberSymbol = unsafe extern "C" fn(Object, i32, *mut u16, i32, *mut i32) -> i32;
type Decimal =
    unsafe extern "C" fn(Object, *const c_char, i32, *mut u16, i32, *mut c_void, *mut i32) -> i32;

struct Api {
    default_locale: DefaultLocale,
    open_collator: OpenCollator,
    close_collator: Close,
    attribute: Attr,
    key: Key,
    open_number: OpenNumber,
    close_number: Close,
    set_currency: SetCurrency,
    number_attribute: NumberAttribute,
    number_symbol: NumberSymbol,
    decimal: Decimal,
}
fn api() -> Option<&'static Api> {
    // windows_icu retains its System32 module reference for process lifetime.
    // These synchronous ICU C exports and their objects remain valid while
    // the module is loaded. Each Locale owns its own handles on its caller's
    // thread; NonNull prevents sharing them across threads.
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {{
                let p=crate::windows_icu::symbol(CStr::from_bytes_with_nul(concat!($name,"\0").as_bytes()).ok()?)?;
                unsafe { std::mem::transmute::<*mut c_void, $ty>(p.as_ptr()) }
            }};
        }
        Some(Api {
            default_locale: symbol!("uloc_getDefault", DefaultLocale),
            open_collator: symbol!("ucol_open", OpenCollator),
            close_collator: symbol!("ucol_close", Close),
            attribute: symbol!("ucol_getAttribute", Attr),
            key: symbol!("ucol_getSortKey", Key),
            open_number: symbol!("unum_open", OpenNumber),
            close_number: symbol!("unum_close", Close),
            set_currency: symbol!("unum_setTextAttribute", SetCurrency),
            number_attribute: symbol!("unum_getAttribute", NumberAttribute),
            number_symbol: symbol!("unum_getSymbol", NumberSymbol),
            decimal: symbol!("unum_formatDecimal", Decimal),
        })
    })
    .as_ref()
}
struct Owned {
    object: NonNull<c_void>,
    close: Close,
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { (self.close)(self.object.as_ptr()) }
    }
}
pub(super) struct Locale {
    api: &'static Api,
    collator: Owned,
    formatter: Owned,
}
impl Locale {
    pub(super) fn open() -> Option<Self> {
        let api = api()?;
        let locale = unsafe { (api.default_locale)() };
        if locale.is_null() {
            return None;
        }
        // ICU owns the default-locale string. Copy it before opening any
        // objects; the owned NUL-terminated copy lives through ucol_open.
        // The ICU default pointer is valid until the default is changed.
        let locale = unsafe { CStr::from_ptr(locale) }.to_owned();
        let raw = locale.to_str().ok()?;
        let (base, options) = raw.split_once('@').unwrap_or((raw, ""));
        if base.split(['_', '-']).next() != Some("en")
            || options
                .split(';')
                .any(|v| v.starts_with("collation=") || v.starts_with("colnumeric="))
        {
            return None;
        }
        let mut status = 0;
        let collator = Owned {
            object: NonNull::new(unsafe { (api.open_collator)(locale.as_ptr(), &mut status) })?,
            close: api.close_collator,
        };
        if status > 0 {
            return None;
        }
        const UCOL_NUMERIC_COLLATION: i32 = 7;
        const UCOL_OFF: i32 = 16;
        let numeric = unsafe {
            (api.attribute)(
                collator.object.as_ptr(),
                UCOL_NUMERIC_COLLATION,
                &mut status,
            )
        };
        if numeric != UCOL_OFF || status > 0 {
            return None;
        }
        status = 0;
        // The original formatOrdinaryMoney explicitly requests en-US.
        let formatter = Owned {
            object: NonNull::new(unsafe {
                (api.open_number)(
                    2,
                    ptr::null(),
                    0,
                    c"en_US".as_ptr(),
                    ptr::null_mut(),
                    &mut status,
                )
            })?,
            close: api.close_number,
        };
        (status <= 0).then_some(Self {
            api,
            collator,
            formatter,
        })
    }
    pub(super) fn sort_key(&self, ascii: &[u8]) -> Option<Vec<u8>> {
        let mut input = [0u16; 68];
        if ascii.len() > input.len() || !ascii.is_ascii() {
            return None;
        }
        for (&b, c) in ascii.iter().zip(&mut input) {
            *c = u16::from(b);
        }
        let mut key = [0u8; 256];
        let n = unsafe {
            (self.api.key)(
                self.collator.object.as_ptr(),
                input.as_ptr(),
                ascii.len() as i32,
                key.as_mut_ptr(),
                key.len() as i32,
            )
        };
        let bytes = key.get(..usize::try_from(n).ok()?)?;
        (bytes.last() == Some(&0)).then(|| bytes.to_vec())
    }
    pub(super) fn money(&self, minor: i64, negative_zero: bool, code: &str) -> Option<String> {
        let currency = OrdinaryCurrency::for_code(code)?;
        let expected = currency.format(minor, negative_zero, false)?;
        // Use the actual host format when its currency data agrees with the
        // packaged original. For example, system ICU 72 uses the ISO code
        // for XCG where the original ICU 76 uses the new Cg. symbol.
        let host = self.system_money(minor, negative_zero, code, currency.digits, &expected);
        Some(host.filter(|s| s == &expected).unwrap_or(expected))
    }
    fn system_money(
        &self,
        minor: i64,
        negative_zero: bool,
        code: &str,
        pinned_digits: u8,
        expected: &str,
    ) -> Option<String> {
        let digits = usize::from(pinned_digits);
        let scale = 10u64.pow(pinned_digits.into());
        let absolute = minor.unsigned_abs();
        let sign = if minor < 0 || minor == 0 && negative_zero {
            "-"
        } else {
            ""
        };
        let decimal = if digits == 0 {
            format!("{sign}{absolute}")
        } else {
            format!("{sign}{}.{:0digits$}", absolute / scale, absolute % scale)
        };
        let code: Vec<u16> = code.encode_utf16().collect();
        let mut status = 0;
        // UNUM_CURRENCY_CODE=5; decimal strings preserve signed zero and
        // minor-unit precision without a floating-point round trip.
        let object = self.formatter.object.as_ptr();
        unsafe {
            (self.api.set_currency)(object, 5, code.as_ptr(), code.len() as i32, &mut status)
        };
        if status > 0 {
            return None;
        }
        const UNUM_MAX_FRACTION_DIGITS: i32 = 6;
        const UNUM_CURRENCY_SYMBOL: i32 = 8;
        let actual_digits =
            unsafe { (self.api.number_attribute)(object, UNUM_MAX_FRACTION_DIGITS) };
        let mut symbol = [0u16; 64];
        let n = unsafe {
            (self.api.number_symbol)(
                object,
                UNUM_CURRENCY_SYMBOL,
                symbol.as_mut_ptr(),
                symbol.len() as i32,
                &mut status,
            )
        };
        if status > 0 || actual_digits != i32::from(pinned_digits) {
            return None;
        }
        let symbol = String::from_utf16(symbol.get(..usize::try_from(n).ok()?)?).ok()?;
        if symbol.is_empty() || !expected.trim_start_matches('-').starts_with(&symbol) {
            return None;
        }
        let mut text = [0u16; 128];
        let n = unsafe {
            (self.api.decimal)(
                object,
                decimal.as_ptr().cast(),
                decimal.len() as i32,
                text.as_mut_ptr(),
                text.len() as i32,
                ptr::null_mut(),
                &mut status,
            )
        };
        if status > 0 {
            return None;
        }
        String::from_utf16(text.get(..usize::try_from(n).ok()?)?).ok()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn system_icu_sort_key_rejects_invalid_input_before_ffi() {
        if let Some(locale) = Locale::open() {
            assert!(locale.sort_key(&[b'A'; 69]).is_none());
            assert!(locale.sort_key(&[0xff]).is_none());
            assert!(locale.sort_key(b"2026-12-20").is_some());
        }
    }
    #[test]
    fn system_icu_activity_amounts_match_the_original_formatter() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let output = std::process::Command::new("node")
            .current_dir(root)
            .arg("test/fixtures/native-finance-currency-matrix.mjs")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let original: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(original["count"], 17576);
        assert_eq!(
            original["sha256"],
            "5aa5e5d7d2589efd1eb12371521616eeaf5582e41dafd4afc73cc4a903793b5c"
        );
        for invalid in original["invalid"].as_array().unwrap() {
            assert!(OrdinaryCurrency::for_code(invalid.as_str().unwrap()).is_none());
        }
        let locale = Locale::open();
        let col = &original["collator"];
        if col["locale"].as_str().unwrap().starts_with("en")
            && col["collation"] == "default"
            && col["numeric"] == false
        {
            assert!(locale.is_some());
        }
        let mut digest = Sha256::new();
        for a in b'A'..=b'Z' {
            for b in b'A'..=b'Z' {
                for c in b'A'..=b'Z' {
                    let bytes = [a, b, c];
                    let code = std::str::from_utf8(&bytes).unwrap();
                    let currency = OrdinaryCurrency::for_code(code).unwrap();
                    let mut row = vec![serde_json::json!(code), serde_json::json!(currency.digits)];
                    for (minor, negative_zero) in [
                        (0, true),
                        (0, false),
                        (-1, false),
                        (12345678901, false),
                        (9007199254740991, false),
                        (-9007199254740991, false),
                    ] {
                        let pinned = currency.format(minor, negative_zero, false).unwrap();
                        if let Some(locale) = &locale {
                            assert_eq!(
                                locale.money(minor, negative_zero, code).as_deref(),
                                Some(pinned.as_str()),
                                "{code}"
                            );
                        }
                        row.push(serde_json::json!(pinned));
                    }
                    digest.update(serde_json::to_vec(&row).unwrap());
                    digest.update(b"\n");
                }
            }
        }
        assert_eq!(
            format!("{:x}", digest.finalize()),
            original["sha256"].as_str().unwrap()
        );
    }
}
