//! Project the labelled amounts returned by the original Meta billing reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BillingCurrency {
    DollarSymbol,
    Usd,
    Eur,
    Gbp,
}

impl BillingCurrency {
    pub fn money(self, cents: u64) -> String {
        let symbol = match self {
            Self::DollarSymbol | Self::Usd => "$",
            Self::Eur => "€",
            Self::Gbp => "£",
        };
        let units = (cents / 100).to_string();
        let mut shown = symbol.to_owned();
        for (index, digit) in units.bytes().enumerate() {
            if index != 0 && (units.len() - index) % 3 == 0 {
                shown.push(',');
            }
            shown.push(char::from(digit));
        }
        format!("{shown}.{:02}", cents % 100)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BillingAmounts {
    pub currency: BillingCurrency,
    pub spent: Option<u64>,
    pub current_balance: Option<u64>,
    pub free_credits: Option<u64>,
    pub payment_threshold: Option<u64>,
    pub alert_limit: Option<u64>,
    pub alert_not_set: bool,
}

fn amount(value: &str) -> Option<(BillingCurrency, u64)> {
    use BillingCurrency::*;
    let (currency, raw) = [
        ("USD", Usd),
        ("EUR", Eur),
        ("GBP", Gbp),
        ("$", DollarSymbol),
        ("€", Eur),
        ("£", Gbp),
    ]
    .into_iter()
    .find_map(|(prefix, currency)| Some((currency, value.strip_prefix(prefix)?)))?;
    let (whole, fraction) = raw.trim_start().split_once('.')?;
    let mut groups = whole.split(',');
    let first = groups.next()?;
    if first.is_empty()
        || !first.bytes().all(|c| c.is_ascii_digit())
        || (whole.contains(',') && first.len() > 3)
        || groups.any(|group| group.len() != 3 || !group.bytes().all(|c| c.is_ascii_digit()))
        || fraction.len() != 2
        || !fraction.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let cents = whole
        .bytes()
        .filter(|&c| c != b',')
        .chain(fraction.bytes())
        .try_fold(0u64, |n, digit| {
            n.checked_mul(10)?.checked_add(u64::from(digit - b'0'))
        })?;
    Some((currency, cents))
}

pub fn parse_billing_text(text: &str) -> Option<BillingAmounts> {
    // The page reader projects from at most 30,000 UTF-16 units.
    if text.encode_utf16().count() > 30_000 {
        return None;
    }
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let read = |labels: &[&str]| {
        let mut positions = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| labels.iter().any(|label| line.eq_ignore_ascii_case(label)));
        let (i, _) = positions.next()?;
        if positions.next().is_some() {
            return None;
        }
        amount(lines.get(i + 1)?)
    };
    let spent = read(&[
        "Month-to-date spend",
        "Spend this month",
        "Total spend this month",
    ]);
    let balance = read(&["Current balance"]);
    let credits = read(&["Free credits in use"]);
    let (currency, _) = spent.or(balance).or(credits)?;
    let matching = |value: Option<(BillingCurrency, u64)>| {
        value
            .filter(|(kind, _)| *kind == currency)
            .map(|(_, cents)| cents)
    };
    Some(BillingAmounts {
        currency,
        spent: matching(spent),
        current_balance: matching(balance),
        free_credits: matching(credits),
        payment_threshold: matching(read(&["Your balance reaches"])),
        alert_limit: matching(read(&["Monthly spend limit alert", "Monthly spend alert"])),
        alert_not_set: lines
            .contains(&"Set a monthly amount to get email alerts as you approach it.")
            && lines.contains(&"Set up"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labelled_balances_match_the_original_billing_reader() {
        let record = parse_billing_text("Current balance\n$0.09\nFree credits in use\n$149.74\nYour balance reaches\n$20.00\nSet a monthly amount to get email alerts as you approach it.\nSet up").unwrap();
        assert_eq!(
            (
                record.current_balance,
                record.free_credits,
                record.payment_threshold,
                record.spent
            ),
            (Some(9), Some(14_974), Some(2_000), None)
        );
        assert!(record.alert_not_set);
        let record = parse_billing_text("Spend this month\nEUR 0.00\nMonthly spend alert\n€ 1,234.09\nCurrent balance\nGBP 7.00").unwrap();
        assert_eq!(record.spent, Some(0));
        assert_eq!(
            record.currency.money(record.alert_limit.unwrap()),
            "€1,234.09"
        );
        assert_eq!(record.current_balance, None);
        for input in [
            "Month-to-date spend\nUSD 25.50\nSpend this month\nUSD 7.00",
            "Current balance\nUSD 12,34.00",
            "Monthly spend alert\n$8.50",
        ] {
            assert!(parse_billing_text(input).is_none());
        }
    }
}
