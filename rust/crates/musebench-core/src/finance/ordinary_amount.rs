//! The original Finance service uses explicit en-US currency formatting.
//! The pinned ICU 76.1 / CLDR 46.0 formatter accepts every three-letter
//! currency code. Most appear as the code, a no-break space and two decimals.
#[derive(Clone, Copy)]
pub struct OrdinaryCurrency {
    pub digits: u8,
    code: [u8; 3],
    prefix: Option<&'static str>,
}
impl OrdinaryCurrency {
    pub fn for_code(code: &str) -> Option<Self> {
        let bytes: [u8; 3] = code.as_bytes().try_into().ok()?;
        if !bytes.iter().all(u8::is_ascii_uppercase) {
            return None;
        }
        let digits = match code {
            "ADP" | "AFN" | "ALL" | "BIF" | "BYR" | "CLP" | "DJF" | "ESP" | "GNF" | "IQD"
            | "IRR" | "ISK" | "ITL" | "JPY" | "KMF" | "KPW" | "KRW" | "LAK" | "LBP" | "LUF"
            | "MGA" | "MGF" | "MMK" | "MRO" | "PYG" | "RSD" | "RWF" | "SLL" | "SOS" | "STD"
            | "SYP" | "TMM" | "TRL" | "UGX" | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF"
            | "YER" | "ZMK" | "ZWD" => 0,
            "BHD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
            "CLF" | "UYW" => 4,
            _ => 2,
        };
        let prefix = match code {
            "AUD" => Some("A$"),
            "BRL" => Some("R$"),
            "CAD" => Some("CA$"),
            "CNY" => Some("CN¥"),
            "EUR" => Some("€"),
            "GBP" => Some("£"),
            "HKD" => Some("HK$"),
            "ILS" => Some("₪"),
            "INR" => Some("₹"),
            "JPY" => Some("¥"),
            "KRW" => Some("₩"),
            "MXN" => Some("MX$"),
            "NZD" => Some("NZ$"),
            "PHP" => Some("₱"),
            "TWD" => Some("NT$"),
            "USD" => Some("$"),
            "VND" => Some("₫"),
            "XAF" => Some("FCFA\u{a0}"),
            "XCD" => Some("EC$"),
            "XCG" => Some("Cg.\u{a0}"),
            "XOF" => Some("F\u{202f}CFA\u{a0}"),
            "XPF" => Some("CFPF\u{a0}"),
            "XXX" => Some("¤"),
            _ => None,
        };
        Some(Self {
            digits,
            code: bytes,
            prefix,
        })
    }
    pub fn format(self, value: i64, negative_zero: bool, question: bool) -> Option<String> {
        let mut absolute = value.unsigned_abs();
        if absolute > 9_007_199_254_740_991 {
            return None;
        }
        let divisor = 10_u64.pow(self.digits.into());
        // formatMoney divides a JavaScript Number first. Beyond this bound
        // the quotient can round across a minor unit. Intl then uses the
        // shortest decimal representation and rounds it half away from zero.
        if question && self.digits != 0 && absolute > 1_000_000_000_000 {
            let quotient = absolute as f64 / divisor as f64;
            let mut buffer = ryu_js::Buffer::new();
            let decimal = buffer.format(quotient);
            // All admitted high-value quotients are inside JS's non-exponent range.
            let (whole, fraction) = decimal.split_once('.').unwrap_or((decimal, ""));
            let mut minor = whole.parse::<u64>().ok()? * divisor;
            let mut decimal_places = divisor;
            for byte in fraction.bytes() {
                if decimal_places == 1 {
                    minor += u64::from(byte >= b'5');
                    break;
                }
                decimal_places /= 10;
                minor += u64::from(byte - b'0') * decimal_places;
            }
            absolute = minor;
        }
        Some(self.render(absolute.into(), value < 0 || value == 0 && negative_zero))
    }
    /// The ledger stores outflows as positive amounts. Transaction lists show
    /// the direction of money moving in or out of the account.
    pub fn format_transaction(self, amount: i64) -> Option<String> {
        let money = self.format(amount.checked_abs()?, false, false)?;
        let sign = match amount.cmp(&0) {
            std::cmp::Ordering::Less => "+",
            std::cmp::Ordering::Greater => "−",
            std::cmp::Ordering::Equal => "",
        };
        Some(format!("{sign}{money}"))
    }
    /// The archive admits 25,000 individually safe integers. A per-currency
    /// total can exceed i64, so format the sum before crossing a JSON boundary.
    pub fn format_total(self, value: i128) -> String {
        self.render(value.unsigned_abs(), value < 0)
    }
    fn render(self, absolute: u128, negative: bool) -> String {
        let divisor = 10_u128.pow(self.digits.into());
        let integer = (absolute / divisor).to_string();
        let mut result = String::new();
        if negative {
            result.push('-');
        }
        match self.prefix {
            Some(prefix) => result.push_str(prefix),
            None => {
                for b in self.code {
                    result.push(char::from(b));
                }
                result.push('\u{a0}');
            }
        }
        for (i, digit) in integer.bytes().enumerate() {
            if i > 0 && (integer.len() - i) % 3 == 0 {
                result.push(',');
            }
            result.push(char::from(digit));
        }
        if self.digits > 0 {
            result.push_str(&format!(
                ".{:0width$}",
                absolute % divisor,
                width = self.digits as usize
            ));
        }
        result
    }
}
