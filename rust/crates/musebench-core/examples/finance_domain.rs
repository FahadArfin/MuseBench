//! Disposable local fixture runner; never used by the production Finance service.
use musebench_core::finance::{
    call,
    currency::{validate_fingerprint, MetadataCurrencyRuntime},
    envelope, CurrencyRuntime, FinanceContext, FinanceError,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    time::Instant,
};

const MAX_FIXTURE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CAPABILITY_BYTES: usize = 4096;

// Disposable runner owns stdin/stdout transport. The portable core receives
// only CurrencyRuntime and has no process, filesystem or network capability.
struct HostRuntime {
    input: RefCell<BufReader<std::io::Stdin>>,
    digits: RefCell<BTreeMap<String, u8>>,
}

fn read_host_response(reader: &mut impl BufRead) -> Result<Value, FinanceError> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_CAPABILITY_BYTES + 2) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| adapter_error("Intl host response cannot be read."))?;
    if bytes.last() != Some(&b'\n') || bytes.len() > MAX_CAPABILITY_BYTES + 1 {
        return Err(adapter_error(
            "Intl host response exceeds the 4 KiB protocol limit.",
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| adapter_error("Intl host response must contain valid JSON."))
}

impl HostRuntime {
    fn request(&self, request: Value) -> Result<Value, FinanceError> {
        let encoded =
            serde_json::to_string(&request).map_err(|_| adapter_error("Invalid Intl request."))?;
        if encoded.len() > MAX_CAPABILITY_BYTES {
            return Err(adapter_error(
                "Intl request exceeds the 4 KiB protocol limit.",
            ));
        }
        {
            let mut output = std::io::stdout().lock();
            writeln!(output, "{}", json!({"capability":request}))
                .and_then(|()| output.flush())
                .map_err(|_| adapter_error("Intl host request cannot be sent."))?;
        }
        let response = read_host_response(&mut *self.input.borrow_mut())?;
        let object = response
            .as_object()
            .ok_or_else(|| adapter_error("Invalid Intl host envelope."))?;
        match response["ok"].as_bool() {
            Some(true) if object.len() == 2 && object.contains_key("value") => {
                Ok(response["value"].clone())
            }
            Some(false) if object.len() == 2 && object.contains_key("error") => {
                Err(serde_json::from_value(response["error"].clone())
                    .map_err(|_| adapter_error("Invalid Intl host error."))?)
            }
            _ => Err(adapter_error("Invalid Intl host envelope.")),
        }
    }
}

impl CurrencyRuntime for HostRuntime {
    fn digits(&self, currency: &str) -> Result<u8, FinanceError> {
        if let Some(value) = self.digits.borrow().get(currency) {
            return Ok(*value);
        }
        let value = self
            .request(json!({"method":"currencyDigits","currency":currency}))?
            .as_u64()
            .filter(|n| *n <= 20)
            .ok_or_else(|| adapter_error("Intl host digits must be an integer from 0 to 20."))?
            as u8;
        self.digits.borrow_mut().insert(currency.into(), value);
        Ok(value)
    }
    fn format_minor(&self, value: f64, currency: &str) -> Result<String, FinanceError> {
        self.request(json!({"method":"formatMoney","value":value,"currency":currency}))?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| adapter_error("Intl host formatting must be a string."))
    }
}

struct FixtureRuntime {
    metadata: MetadataCurrencyRuntime,
    formatting: Value,
}

fn same_number(value: &Value, number: f64) -> bool {
    // as_f64 reads integer-valued serde_json::Number too. Null is not numeric.
    value
        .as_f64()
        .is_some_and(|actual| actual.to_bits() == number.to_bits())
}

impl CurrencyRuntime for FixtureRuntime {
    fn digits(&self, currency: &str) -> Result<u8, FinanceError> {
        self.metadata.digits(currency)
    }

    fn format_minor(&self, value: f64, currency: &str) -> Result<String, FinanceError> {
        for case in self.formatting["cases"].as_array().into_iter().flatten() {
            let args = case["args"].as_array();
            if case["export"] != "formatMoney" {
                continue;
            }
            let Some(args) = args else {
                continue;
            };
            let supplied_currency = match args.get(1) {
                None => Some("USD"),
                Some(value) => value.as_str(),
            };
            if args
                .first()
                .is_some_and(|argument| same_number(argument, value))
                && supplied_currency == Some(currency)
            {
                return match case["expected"]["ok"].as_bool() {
                    Some(true) => case["expected"]["value"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(FinanceError::unavailable_format),
                    Some(false) => serde_json::from_value(case["expected"]["error"].clone())
                        .map_err(|_| FinanceError::unavailable_format())
                        .and_then(Err),
                    None => Err(FinanceError::unavailable_format()),
                };
            }
        }
        Err(FinanceError::unavailable_format())
    }
}

fn adapter_error(message: impl Into<String>) -> FinanceError {
    FinanceError {
        name: "FinanceFixtureAdapterError".into(),
        message: message.into(),
        code: Some("INVALID_FINANCE_FIXTURE".into()),
    }
}

fn read_fixture(path: &str) -> Result<Value, FinanceError> {
    if !Path::new(path).is_absolute() {
        return Err(adapter_error("Fixture paths must be absolute."));
    }
    let file =
        std::fs::File::open(path).map_err(|_| adapter_error("Fixture file cannot be read."))?;
    parse_fixture_reader(file)
}

fn parse_fixture_reader(reader: impl Read) -> Result<Value, FinanceError> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FIXTURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| adapter_error("Fixture file cannot be read."))?;
    if bytes.len() > MAX_FIXTURE_BYTES as usize {
        return Err(adapter_error("Fixture exceeds the 8 MiB adapter limit."));
    }
    serde_json::from_slice(&bytes).map_err(|_| adapter_error("Fixture must contain valid JSON."))
}

struct Output {
    serialized: String,
    measurement: Option<Value>,
}

fn run() -> Result<Output, FinanceError> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let live_host =
        arguments.len() == 3 && arguments[0] == "--request" && arguments[2] == "--intl-host";
    if !live_host && arguments.len() != 6 {
        return Err(adapter_error(
            "Use --request <absolute-file> --intl-host, or --request <absolute-file> --currency <absolute-metadata-file> --format-fixture <absolute-file>.",
        ));
    }
    let mut options = BTreeMap::new();
    for pair in arguments.as_chunks::<2>().0 {
        if !["--request", "--currency", "--format-fixture"].contains(&pair[0].as_str())
            || options.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err(adapter_error("Unknown or duplicate adapter argument."));
        }
    }
    let request = read_fixture(options["--request"])?;
    let runtime: Box<dyn CurrencyRuntime> = if live_host {
        Box::new(HostRuntime {
            input: RefCell::new(BufReader::new(std::io::stdin())),
            digits: RefCell::new(BTreeMap::new()),
        })
    } else {
        let metadata = MetadataCurrencyRuntime::from_value(&read_fixture(options["--currency"])?)?;
        let formatting = read_fixture(options["--format-fixture"])?;
        validate_fingerprint(&formatting)?;
        Box::new(FixtureRuntime {
            metadata,
            formatting,
        })
    };
    let name = request["export"]
        .as_str()
        .ok_or_else(|| adapter_error("Request export must be a string."))?;
    let args = request["args"].as_array().ok_or_else(|| {
        adapter_error("Request args must be an array; omission and null are distinct.")
    })?;
    let today = request["today"]
        .as_str()
        .ok_or_else(|| adapter_error("Request must supply fixed today."))?;
    let begin = Instant::now();
    let result = call(
        name,
        args,
        &FinanceContext {
            today,
            currency: runtime.as_ref(),
        },
    );
    let kernel_ms = begin.elapsed().as_secs_f64() * 1000.0;
    let value = envelope(result);
    let begin = Instant::now();
    let serialized =
        serde_json::to_string(&value).map_err(|_| adapter_error("Result serialization failed."))?;
    let serialization_ms = begin.elapsed().as_secs_f64() * 1000.0;
    Ok(Output {
        serialized,
        measurement: (request["measure"] == true)
            .then(|| json!({"kernelMs":kernel_ms,"serializationMs":serialization_ms})),
    })
}

fn main() {
    match run() {
        Ok(output) => {
            if let Some(measurement) = output.measurement {
                println!("{}", json!({"measurement":measurement}));
            }
            println!("{}", output.serialized);
        }
        Err(error) => println!("{}", envelope(Err(error))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::Cell, io::Cursor};

    #[test]
    fn fixture_reader_caps_stream_growth_and_accepts_exact_limit() {
        let mut bytes = vec![b' '; MAX_FIXTURE_BYTES as usize];
        bytes[..2].copy_from_slice(b"{}");
        assert_eq!(
            parse_fixture_reader(Cursor::new(&bytes)).unwrap(),
            json!({})
        );

        // Additional bytes model growth after an earlier file-size observation.
        // Valid trailing whitespace would otherwise parse successfully.
        bytes.extend_from_slice(&[b' '; 257]);
        struct CountedReader<'a> {
            reader: Cursor<Vec<u8>>,
            consumed: &'a Cell<usize>,
        }
        impl Read for CountedReader<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let count = self.reader.read(buffer)?;
                self.consumed.set(self.consumed.get() + count);
                Ok(count)
            }
        }
        let consumed = Cell::new(0);
        let result = parse_fixture_reader(CountedReader {
            reader: Cursor::new(bytes),
            consumed: &consumed,
        });
        assert_eq!(
            consumed.get(),
            MAX_FIXTURE_BYTES as usize + 1,
            "must stop reading at the first byte beyond the limit"
        );
        let error = result.unwrap_err();
        assert_eq!(error.code.as_deref(), Some("INVALID_FINANCE_FIXTURE"));
        assert_eq!(error.message, "Fixture exceeds the 8 MiB adapter limit.");
    }

    #[test]
    fn formatter_fixture_accepts_integer_numbers_and_preserves_null_and_negative_zero() {
        assert!(same_number(&json!(123), 123.0));
        assert!(!same_number(&Value::Null, 0.0));
        assert!(!same_number(&json!(-0.0), 0.0));
        assert!(same_number(&json!(-0.0), -0.0));
    }

    #[test]
    fn host_response_reader_enforces_byte_cap_before_json_parsing() {
        let mut exact = b"{}".to_vec();
        exact.resize(MAX_CAPABILITY_BYTES, b' ');
        exact.push(b'\n');
        assert_eq!(
            read_host_response(&mut Cursor::new(exact)).unwrap(),
            json!({})
        );
        let mut too_large = b"{}".to_vec();
        too_large.resize(MAX_CAPABILITY_BYTES + 1, b' ');
        too_large.push(b'\n');
        assert!(read_host_response(&mut Cursor::new(too_large))
            .unwrap_err()
            .message
            .contains("4 KiB"));
        assert!(read_host_response(&mut Cursor::new(b"{}".to_vec())).is_err());
    }
}
