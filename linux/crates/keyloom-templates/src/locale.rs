//! Locale data for templates: case mapping, week rules, date symbols and number formatting.
//!
//! macOS formats with ICU through Foundation. Linux has no shared equivalent, so this module carries the CLDR data the
//! template functions need (docs/user-guide/templates.md promises: medium date and short time styles, ICU date
//! patterns, grouped numbers and currencies in the user's locale) for these languages: English (US, UK/Ireland and
//! the 12-hour Commonwealth variants such as en_IN and en_AU), German, French, Spanish, Italian, Portuguese and Dutch.
//! Other languages use English (US) names and styles with their own region's week rules. Values follow CLDR 42+
//! (macOS 14 and later), e.g. a narrow no-break space (U+202F) before "AM" in English short times.

use crate::decimal::Decimal;

/// A locale identifier such as `en_US`, `de_DE` or `en_US_POSIX` (Foundation `Locale(identifier:)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locale {
    identifier: String,
    language: String,
    region: Option<String>,
}

impl Locale {
    /// Accepts `en_US`, `en-US`, `de_DE.UTF-8`, `sr_RS@latin`, `C` and `POSIX`.
    pub fn new(identifier: &str) -> Locale {
        let base = identifier
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('-', "_");
        let base = if base.is_empty() || base == "C" || base == "POSIX" {
            "en_US_POSIX".to_string()
        } else {
            base
        };
        let mut parts = base.split('_');
        let language = parts.next().unwrap_or("en").to_ascii_lowercase();
        let region = parts
            .find(|p| {
                (p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()))
                    || (p.len() == 3 && p.chars().all(|c| c.is_ascii_digit()))
            })
            .map(|p| p.to_ascii_uppercase());
        Locale {
            identifier: base,
            language,
            region,
        }
    }

    /// The user's locale from the environment (`LC_ALL`, `LC_TIME`, `LANG`), like `Locale.current`.
    pub fn current() -> Locale {
        Self::from_env(|k| std::env::var(k).ok())
    }

    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Locale {
        ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .filter_map(|k| get(k).filter(|v| !v.is_empty()))
            .map(|v| Locale::new(&v))
            .next()
            .unwrap_or_else(|| Locale::new("en_US"))
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    /// The region, or the language's most likely one (CLDR likely subtags) when the identifier has none.
    fn region(&self) -> &str {
        if let Some(r) = &self.region {
            return r;
        }
        match self.language.as_str() {
            "en" => "US",
            "de" => "DE",
            "fr" => "FR",
            "es" => "ES",
            "it" => "IT",
            "pt" => "BR",
            "nl" => "NL",
            "ja" => "JP",
            "zh" => "CN",
            "ko" => "KR",
            "hi" | "bn" | "ta" | "te" | "mr" | "gu" | "kn" | "ml" | "pa" => "IN",
            "ru" => "RU",
            "ar" => "EG",
            "he" => "IL",
            "sv" => "SE",
            "da" => "DK",
            "nb" | "no" | "nn" => "NO",
            "fi" => "FI",
            "pl" => "PL",
            "tr" => "TR",
            _ => "001",
        }
    }

    /// First day of the week, 1 (Sunday) … 7 (Saturday), from CLDR `firstDay`.
    pub(crate) fn first_weekday(&self) -> u32 {
        const SUNDAY: &[&str] = &[
            "AG", "AS", "BD", "BR", "BS", "BT", "BW", "BZ", "CA", "CN", "CO", "DM", "DO", "ET",
            "GT", "GU", "HK", "HN", "ID", "IL", "IN", "JM", "JP", "KE", "KH", "KR", "LA", "MH",
            "MM", "MO", "MT", "MX", "MZ", "NI", "NP", "PA", "PE", "PH", "PK", "PR", "PT", "PY",
            "SA", "SG", "SV", "TH", "TT", "TW", "UM", "US", "VE", "VI", "WS", "YE", "ZA", "ZW",
        ];
        const SATURDAY: &[&str] = &[
            "AE", "AF", "BH", "DJ", "DZ", "EG", "IQ", "IR", "JO", "KW", "LY", "OM", "QA", "SD",
            "SY",
        ];
        let r = self.region();
        if SUNDAY.contains(&r) {
            1
        } else if SATURDAY.contains(&r) {
            7
        } else {
            2
        }
    }

    /// CLDR `minDays`: 4 in most of Europe (ISO weeks), else 1.
    pub(crate) fn minimum_days_in_first_week(&self) -> u32 {
        const FOUR: &[&str] = &[
            "AD", "AN", "AT", "AX", "BE", "BG", "CH", "CZ", "DE", "DK", "EE", "ES", "FI", "FJ",
            "FO", "FR", "GB", "GF", "GG", "GI", "GP", "GR", "HU", "IE", "IM", "IS", "IT", "JE",
            "LI", "LT", "LU", "MC", "MQ", "NL", "NO", "PL", "PT", "RE", "RU", "SE", "SJ", "SK",
            "SM", "VA",
        ];
        if FOUR.contains(&self.region()) { 4 } else { 1 }
    }

    fn turkic(&self) -> bool {
        self.language == "tr" || self.language == "az"
    }

    /// `uppercased(with:)`.
    pub(crate) fn uppercase(&self, s: &str) -> String {
        if self.turkic() {
            s.replace('i', "İ").to_uppercase()
        } else {
            s.to_uppercase()
        }
    }

    /// `lowercased(with:)`.
    pub(crate) fn lowercase(&self, s: &str) -> String {
        if self.turkic() {
            s.replace('I', "ı").replace('İ', "i").to_lowercase()
        } else {
            s.to_lowercase()
        }
    }

    /// `capitalized(with:)`: the first character of each word titlecased, the others lowercased. As in Foundation,
    /// a word is a run of letters and digits, also joined by `_` and by an apostrophe or middle dot between two of
    /// them ("don't" → "Don't", "3rd" → "3rd", "foo_bar" → "Foo_bar"); other characters separate words.
    pub(crate) fn capitalized(&self, s: &str) -> String {
        let graphemes: Vec<&str> = crate::text::graphemes(s).collect();
        let word_char = |g: Option<&&str>| {
            g.and_then(|g| g.chars().next())
                .is_some_and(char::is_alphanumeric)
        };
        let mut out = String::with_capacity(s.len());
        let mut in_word = false;
        for (i, g) in graphemes.iter().enumerate() {
            let first = g.chars().next().unwrap_or(' ');
            if first.is_alphanumeric() {
                if in_word {
                    out.push_str(&self.lowercase(g));
                } else {
                    let split = first.len_utf8();
                    out.push_str(&self.titlecase(first));
                    out.push_str(&self.lowercase(&g[split..]));
                }
                in_word = true;
            } else {
                out.push_str(g);
                in_word = in_word
                    && (first == '_'
                        || (matches!(first, '\'' | '\u{2019}' | '\u{B7}')
                            && word_char(graphemes.get(i + 1))));
            }
        }
        out
    }

    /// Unicode titlecase of one character: the digraphs have their own form (ǆ → ǅ); otherwise the uppercase with
    /// any expansion after its first character lowercased (ß → Ss, ﬁ → Fi).
    fn titlecase(&self, c: char) -> String {
        match c {
            '\u{1C4}'..='\u{1C6}' => "\u{1C5}".into(),
            '\u{1C7}'..='\u{1C9}' => "\u{1C8}".into(),
            '\u{1CA}'..='\u{1CC}' => "\u{1CB}".into(),
            '\u{1F1}'..='\u{1F3}' => "\u{1F2}".into(),
            _ => {
                let upper = self.uppercase(c.encode_utf8(&mut [0; 4]));
                let split = upper.chars().next().map_or(0, char::len_utf8);
                format!("{}{}", &upper[..split], self.lowercase(&upper[split..]))
            }
        }
    }

    pub(crate) fn date_symbols(&self) -> &'static DateSymbols {
        match self.language.as_str() {
            "de" => &DE,
            "fr" => &FR,
            "es" => match self.region() {
                "MX" => &ES_MX,
                "US" => &ES_US,
                "419" => &ES_419,
                _ => &ES,
            },
            "it" => &IT,
            "pt" if self.region() == "PT" => &PT_PT,
            "pt" => &PT,
            "nl" => &NL,
            "en" => match self.region() {
                "GB" => &EN_GB,
                "IE" => &EN_IE,
                "MT" | "ZA" | "NG" | "KE" => &EN_001_24H,
                "AU" => &EN_AU,
                "IN" | "NZ" | "SG" | "PK" | "HK" | "MY" => &EN_IN,
                _ => &EN_US,
            },
            _ => &EN_US,
        }
    }

    fn number_symbols(&self) -> NumberSymbols {
        let en = NumberSymbols {
            decimal: ".",
            group: ",",
            currency_group: None,
            min_grouping: 1,
            indian: false,
            currency_suffix: false,
            currency_space: false,
        };
        // CLDR regional overrides first, then the language's own symbols.
        match (self.language.as_str(), self.region()) {
            ("en", "IN") => return NumberSymbols { indian: true, ..en },
            ("en", "ZA") => {
                return NumberSymbols {
                    decimal: ",",
                    group: "\u{A0}",
                    ..en
                };
            }
            ("es", "MX" | "US" | "419") => return en,
            ("de" | "fr" | "it", "CH" | "LI") => {
                return NumberSymbols {
                    group: "'",
                    min_grouping: if self.language == "it" { 2 } else { 1 },
                    currency_space: true,
                    ..en
                };
            }
            ("de", "AT") => {
                return NumberSymbols {
                    decimal: ",",
                    group: "\u{A0}",
                    currency_group: Some("."),
                    currency_space: true,
                    ..en
                };
            }
            _ => {}
        }
        match self.language.as_str() {
            "hi" | "bn" | "mr" | "gu" | "ta" | "te" | "kn" | "ml" | "pa" => {
                NumberSymbols { indian: true, ..en }
            }
            "de" => NumberSymbols {
                decimal: ",",
                group: ".",
                currency_suffix: true,
                ..en
            },
            "fr" => NumberSymbols {
                decimal: ",",
                group: "\u{202F}",
                currency_suffix: true,
                ..en
            },
            "es" => NumberSymbols {
                decimal: ",",
                group: ".",
                min_grouping: 2,
                currency_suffix: true,
                ..en
            },
            "it" => NumberSymbols {
                decimal: ",",
                group: ".",
                currency_suffix: true,
                ..en
            },
            "pt" if self.region() == "PT" => NumberSymbols {
                decimal: ",",
                group: "\u{A0}",
                min_grouping: 2,
                currency_suffix: true,
                ..en
            },
            "pt" | "nl" => NumberSymbols {
                decimal: ",",
                group: ".",
                ..en
            },
            _ => en,
        }
    }

    /// The symbol of a currency in this locale (CLDR); the ISO code where CLDR has no symbol.
    fn currency_symbol(&self, code: &str) -> String {
        let region = self.region();
        let local = region_currency(region) == Some(code);
        let symbol = match self.language.as_str() {
            "en" => {
                let commonwealth = !matches!(
                    region,
                    "US" | "001" | "PR" | "UM" | "VI" | "AS" | "GU" | "MH" | "PH"
                );
                match code {
                    _ if region == "AU" && !local => code, // en_AU: ISO codes for foreign currencies
                    "USD" if region == "IN" => "$",
                    "USD" if commonwealth => "US$",
                    "JPY" if commonwealth => "JP¥",
                    "AUD" | "CAD" | "NZD" | "SGD" | "HKD" | "JMD" | "TTD" | "BSD" | "BBD"
                    | "BZD" | "FJD"
                        if local =>
                    {
                        "$"
                    }
                    _ => match code {
                        "USD" => "$",
                        "EUR" => "€",
                        "GBP" => "£",
                        "JPY" => "¥",
                        "INR" => "₹",
                        "CNY" => "CN¥",
                        "CAD" => "CA$",
                        "AUD" => "A$",
                        "HKD" => "HK$",
                        "MXN" => "MX$",
                        "NZD" => "NZ$",
                        "BRL" => "R$",
                        "ILS" => "₪",
                        "KRW" => "₩",
                        "TWD" => "NT$",
                        "VND" => "₫",
                        "PHP" => "₱",
                        "XAF" => "FCFA",
                        "XOF" => "F\u{202F}CFA",
                        "XCD" => "EC$",
                        "XPF" => "CFPF",
                        _ => code,
                    },
                }
            }
            "de" => match code {
                "EUR" if matches!(region, "CH" | "LI") => "EUR",
                "EUR" => "€",
                "USD" => "$",
                "GBP" => "£",
                "JPY" => "¥",
                "INR" => "₹",
                "CNY" => "CN¥",
                "BRL" => "R$",
                "ILS" => "₪",
                "KRW" => "₩",
                _ => code,
            },
            "fr" => match code {
                "EUR" => "€",
                "USD" => "$US",
                "GBP" => "£GB",
                "INR" => "₹",
                "CAD" if local => "$",
                "CAD" => "$CA",
                "AUD" => "$AU",
                "ILS" => "₪",
                "KRW" => "₩",
                "XAF" => "FCFA",
                "XOF" => "F\u{202F}CFA",
                _ => code,
            },
            "es" if matches!(region, "MX" | "419") => {
                if local {
                    "$"
                } else {
                    code
                }
            }
            "es" if region == "US" => match code {
                "USD" => "$",
                "EUR" => "€",
                "JPY" => "¥",
                _ => code,
            },
            "es" => match code {
                "EUR" => "€",
                "USD" if region == "US" || local => "$",
                "USD" => "US$",
                "MXN" if local => "$",
                "INR" => "₹",
                _ => code,
            },
            "it" => match code {
                "EUR" => "€",
                "GBP" => "£",
                "INR" => "₹",
                "BRL" => "BRL",
                _ => code,
            },
            "pt" => match code {
                "BRL" => "R$",
                "EUR" => "€",
                "USD" => "US$",
                "GBP" => "£",
                "JPY" => "JP¥",
                "INR" => "₹",
                _ => code,
            },
            "nl" => match code {
                "EUR" => "€",
                "USD" => "US$",
                "GBP" => "£",
                "JPY" => "JP¥",
                "INR" => "₹",
                _ => code,
            },
            _ => match code {
                "USD" => "US$",
                "EUR" => "€",
                "GBP" => "£",
                "JPY" => "JP¥",
                "INR" => "₹",
                _ => code,
            },
        };
        symbol.to_string()
    }

    /// `NumberFormatter` with `.decimal` (or `.currency`) style, grouping, `.halfUp` rounding and fixed `places`
    /// (default: the currency's digits, else 0–10 as needed).
    pub(crate) fn format_number(
        &self,
        value: Decimal,
        places: Option<usize>,
        currency: Option<&str>,
    ) -> String {
        let mut symbols = self.number_symbols();
        if currency.is_some() {
            symbols.group = symbols.currency_group.unwrap_or(symbols.group);
        }
        let (min, max) = match (places, currency) {
            (Some(p), _) => (p, p),
            (None, Some(code)) => (currency_digits(code), currency_digits(code)),
            (None, None) => (0, crate::ast::TemplateLimits::ROUND_PLACES),
        };
        let rounded = value.rounded(max as i32);
        let (int, mut frac) = rounded.parts();
        while frac.len() < min {
            frac.push('0');
        }
        let mut number = group(&int, &symbols);
        if !frac.is_empty() {
            number.push_str(symbols.decimal);
            number.push_str(&frac);
        }
        // Like NumberFormatter, a negative value that rounds to zero keeps its sign ("-0").
        let negative = value.is_negative() && !value.is_zero();
        let Some(code) = currency else {
            return if negative {
                format!("-{number}")
            } else {
                number
            };
        };
        let symbol = self.currency_symbol(code);
        let sign = if negative { "-" } else { "" };
        if symbols.currency_suffix {
            return format!("{sign}{number}\u{A0}{symbol}");
        }
        match self.language.as_str() {
            "nl" | "fr" => format!("{symbol}\u{A0}{sign}{number}"),
            "pt" => format!("{sign}{symbol}\u{A0}{number}"),
            _ if symbols.currency_space => format!("{sign}{symbol}\u{A0}{number}"),
            _ => {
                // ICU currency spacing: a symbol ending in a letter is separated from the digits.
                let spacing = if symbol.chars().last().is_some_and(char::is_alphabetic) {
                    "\u{A0}"
                } else {
                    ""
                };
                format!("{sign}{symbol}{spacing}{number}")
            }
        }
    }
}

struct NumberSymbols {
    decimal: &'static str,
    group: &'static str,
    /// A different group separator in currency amounts (de_AT: "1 234,50" but "€ 1.234,50").
    currency_group: Option<&'static str>,
    /// CLDR `minimumGroupingDigits`: 2 means 1234 stays ungrouped (Spanish).
    min_grouping: usize,
    /// Indian grouping: 12,34,567.
    indian: bool,
    currency_suffix: bool,
    /// The symbol goes before the amount with a no-break space ("CHF 5.00", "€ 1.234,50").
    currency_space: bool,
}

fn group(int: &str, s: &NumberSymbols) -> String {
    if int.len() < 4 || (s.min_grouping == 2 && int.len() < 5) {
        return int.to_string();
    }
    let (head, last3) = int.split_at(int.len() - 3);
    let size = if s.indian { 2 } else { 3 };
    let mut groups: Vec<&str> = Vec::new();
    let mut rest = head;
    while rest.len() > size {
        let (h, t) = rest.split_at(rest.len() - size);
        groups.push(t);
        rest = h;
    }
    groups.push(rest);
    groups.reverse();
    groups.push(last3);
    groups.join(s.group)
}

/// ISO 4217 fraction digits (ICU `currencyData`, non-cash).
fn currency_digits(code: &str) -> usize {
    match code {
        "ADP" | "AFN" | "ALL" | "BIF" | "BYR" | "CLP" | "DJF" | "ESP" | "GNF" | "IQD" | "IRR"
        | "ISK" | "ITL" | "JPY" | "KMF" | "KPW" | "KRW" | "LAK" | "LBP" | "LUF" | "MGA" | "MGF"
        | "MMK" | "MRO" | "PYG" | "RSD" | "RWF" | "SLL" | "SOS" | "STD" | "SYP" | "TMM" | "TRL"
        | "UGX" | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" | "YER" | "ZMK" | "ZWD" => 0,
        "BHD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

fn region_currency(region: &str) -> Option<&'static str> {
    Some(match region {
        "US" | "PR" | "EC" | "SV" | "PA" => "USD",
        "CA" => "CAD",
        "AU" => "AUD",
        "NZ" => "NZD",
        "SG" => "SGD",
        "HK" => "HKD",
        "MX" => "MXN",
        "IN" => "INR",
        "GB" => "GBP",
        "JM" => "JMD",
        "TT" => "TTD",
        "BS" => "BSD",
        "BB" => "BBD",
        "BZ" => "BZD",
        "FJ" => "FJD",
        _ => return None,
    })
}

/// `Locale.commonISOCurrencyCodes`.
pub(crate) fn is_common_currency_code(code: &str) -> bool {
    const CODES: &[&str] = &[
        "AED", "AFN", "ALL", "AMD", "ANG", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT",
        "BGN", "BHD", "BIF", "BMD", "BND", "BOB", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD",
        "CDF", "CHF", "CLP", "CNY", "COP", "CRC", "CUC", "CUP", "CVE", "CZK", "DJF", "DKK", "DOP",
        "DZD", "EGP", "ERN", "ETB", "EUR", "FJD", "FKP", "GBP", "GEL", "GHS", "GIP", "GMD", "GNF",
        "GTQ", "GYD", "HKD", "HNL", "HRK", "HTG", "HUF", "IDR", "ILS", "INR", "IQD", "IRR", "ISK",
        "JMD", "JOD", "JPY", "KES", "KGS", "KHR", "KMF", "KPW", "KRW", "KWD", "KYD", "KZT", "LAK",
        "LBP", "LKR", "LRD", "LSL", "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP", "MRU",
        "MUR", "MVR", "MWK", "MXN", "MYR", "MZN", "NAD", "NGN", "NIO", "NOK", "NPR", "NZD", "OMR",
        "PAB", "PEN", "PGK", "PHP", "PKR", "PLN", "PYG", "QAR", "RON", "RSD", "RUB", "RWF", "SAR",
        "SBD", "SCR", "SDG", "SEK", "SGD", "SHP", "SLE", "SLL", "SOS", "SRD", "SSP", "STN", "SVC",
        "SYP", "SZL", "THB", "TJS", "TMT", "TND", "TOP", "TRY", "TTD", "TWD", "TZS", "UAH", "UGX",
        "USD", "UYU", "UZS", "VES", "VND", "VUV", "WST", "XAF", "XCD", "XCG", "XOF", "XPF", "YER",
        "ZAR", "ZMW", "ZWL",
    ];
    CODES.contains(&code)
}

/// CLDR names and styles used by the date formatter. Weekdays start on Sunday.
pub(crate) struct DateSymbols {
    pub(crate) months_wide: [&'static str; 12],
    pub(crate) months_abbr: [&'static str; 12],
    pub(crate) months_abbr_standalone: [&'static str; 12],
    pub(crate) months_narrow: [&'static str; 12],
    pub(crate) weekdays_wide: [&'static str; 7],
    pub(crate) weekdays_abbr: [&'static str; 7],
    pub(crate) weekdays_abbr_standalone: [&'static str; 7],
    pub(crate) weekdays_short: [&'static str; 7],
    pub(crate) weekdays_narrow: [&'static str; 7],
    pub(crate) am_pm: [&'static str; 2],
    pub(crate) eras_abbr: [&'static str; 2],
    pub(crate) eras_wide: [&'static str; 2],
    pub(crate) quarters_abbr: [&'static str; 4],
    pub(crate) quarters_wide: [&'static str; 4],
    /// `DateFormatter.dateStyle = .medium`.
    pub(crate) medium_date: &'static str,
    /// `DateFormatter.timeStyle = .short`.
    pub(crate) short_time: &'static str,
}

const EN_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const EN_MONTHS_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const EN_001_MONTHS_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sept", "Oct", "Nov", "Dec",
];
const NARROW_MONTHS: [&str; 12] = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];
const EN_DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const EN_DAYS_ABBR: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const EN_US: DateSymbols = DateSymbols {
    months_wide: EN_MONTHS,
    months_abbr: EN_MONTHS_ABBR,
    months_abbr_standalone: EN_MONTHS_ABBR,
    months_narrow: NARROW_MONTHS,
    weekdays_wide: EN_DAYS,
    weekdays_abbr: EN_DAYS_ABBR,
    weekdays_abbr_standalone: EN_DAYS_ABBR,
    weekdays_short: ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"],
    weekdays_narrow: ["S", "M", "T", "W", "T", "F", "S"],
    am_pm: ["AM", "PM"],
    eras_abbr: ["BC", "AD"],
    eras_wide: ["Before Christ", "Anno Domini"],
    quarters_abbr: ["Q1", "Q2", "Q3", "Q4"],
    quarters_wide: ["1st quarter", "2nd quarter", "3rd quarter", "4th quarter"],
    medium_date: "MMM d, y",
    short_time: "h:mm\u{202F}a",
};

const EN_GB: DateSymbols = DateSymbols {
    months_abbr: EN_001_MONTHS_ABBR,
    months_abbr_standalone: EN_001_MONTHS_ABBR,
    am_pm: ["am", "pm"],
    medium_date: "d MMM y",
    short_time: "HH:mm",
    ..EN_US
};

/// en_IN, en_NZ, en_SG…: 12-hour with "AM".
const EN_IN: DateSymbols = DateSymbols {
    am_pm: ["AM", "PM"],
    short_time: "h:mm\u{202F}a",
    ..EN_GB
};

const EN_AU: DateSymbols = DateSymbols {
    short_time: "h:mm\u{202F}a",
    ..EN_GB
};

const EN_IE: DateSymbols = DateSymbols {
    am_pm: ["a.m.", "p.m."],
    ..EN_GB
};

/// en_ZA, en_MT, en_NG, en_KE: 24-hour, "AM" in patterns with `a`.
const EN_001_24H: DateSymbols = DateSymbols {
    am_pm: ["AM", "PM"],
    ..EN_GB
};

const DE: DateSymbols = DateSymbols {
    months_wide: [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
    months_abbr: [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ],
    months_abbr_standalone: [
        "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
    ],
    months_narrow: NARROW_MONTHS,
    weekdays_wide: [
        "Sonntag",
        "Montag",
        "Dienstag",
        "Mittwoch",
        "Donnerstag",
        "Freitag",
        "Samstag",
    ],
    weekdays_abbr: ["So.", "Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa."],
    weekdays_abbr_standalone: ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"],
    weekdays_short: ["So.", "Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa."],
    weekdays_narrow: ["S", "M", "D", "M", "D", "F", "S"],
    am_pm: ["AM", "PM"],
    eras_abbr: ["v. Chr.", "n. Chr."],
    eras_wide: ["v. Chr.", "n. Chr."],
    quarters_abbr: ["Q1", "Q2", "Q3", "Q4"],
    quarters_wide: ["1. Quartal", "2. Quartal", "3. Quartal", "4. Quartal"],
    medium_date: "dd.MM.y",
    short_time: "HH:mm",
};

const FR: DateSymbols = DateSymbols {
    months_wide: [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    months_abbr: [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ],
    months_abbr_standalone: [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ],
    months_narrow: NARROW_MONTHS,
    weekdays_wide: [
        "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
    ],
    weekdays_abbr: ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
    weekdays_abbr_standalone: ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
    weekdays_short: ["di", "lu", "ma", "me", "je", "ve", "sa"],
    weekdays_narrow: ["D", "L", "M", "M", "J", "V", "S"],
    am_pm: ["AM", "PM"],
    eras_abbr: ["av. J.-C.", "ap. J.-C."],
    eras_wide: ["avant Jésus-Christ", "après Jésus-Christ"],
    quarters_abbr: ["T1", "T2", "T3", "T4"],
    quarters_wide: [
        "1er trimestre",
        "2e trimestre",
        "3e trimestre",
        "4e trimestre",
    ],
    medium_date: "d MMM y",
    short_time: "HH:mm",
};

const ES: DateSymbols = DateSymbols {
    months_wide: [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    months_abbr: [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
    ],
    months_abbr_standalone: [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
    ],
    months_narrow: ["E", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"],
    weekdays_wide: [
        "domingo",
        "lunes",
        "martes",
        "miércoles",
        "jueves",
        "viernes",
        "sábado",
    ],
    weekdays_abbr: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
    weekdays_abbr_standalone: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
    weekdays_short: ["DO", "LU", "MA", "MI", "JU", "VI", "SA"],
    weekdays_narrow: ["D", "L", "M", "X", "J", "V", "S"],
    am_pm: ["a.\u{A0}m.", "p.\u{A0}m."],
    eras_abbr: ["a. C.", "d. C."],
    eras_wide: ["antes de Cristo", "después de Cristo"],
    quarters_abbr: ["T1", "T2", "T3", "T4"],
    quarters_wide: [
        "1.er trimestre",
        "2.º trimestre",
        "3.er trimestre",
        "4.º trimestre",
    ],
    medium_date: "d MMM y",
    short_time: "H:mm",
};

const ES_MX: DateSymbols = DateSymbols {
    am_pm: ["am", "pm"],
    short_time: "h:mm\u{202F}a",
    ..ES
};

const ES_419: DateSymbols = DateSymbols {
    am_pm: ["a.m.", "p.m."],
    short_time: "h:mm\u{202F}a",
    ..ES
};

const ES_US: DateSymbols = DateSymbols {
    medium_date: "MMM d, y",
    ..ES_419
};

const IT: DateSymbols = DateSymbols {
    months_wide: [
        "gennaio",
        "febbraio",
        "marzo",
        "aprile",
        "maggio",
        "giugno",
        "luglio",
        "agosto",
        "settembre",
        "ottobre",
        "novembre",
        "dicembre",
    ],
    months_abbr: [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ],
    months_abbr_standalone: [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ],
    months_narrow: ["G", "F", "M", "A", "M", "G", "L", "A", "S", "O", "N", "D"],
    weekdays_wide: [
        "domenica",
        "lunedì",
        "martedì",
        "mercoledì",
        "giovedì",
        "venerdì",
        "sabato",
    ],
    weekdays_abbr: ["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
    weekdays_abbr_standalone: ["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
    weekdays_short: ["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
    weekdays_narrow: ["D", "L", "M", "M", "G", "V", "S"],
    am_pm: ["AM", "PM"],
    eras_abbr: ["a.C.", "d.C."],
    eras_wide: ["avanti Cristo", "dopo Cristo"],
    quarters_abbr: ["T1", "T2", "T3", "T4"],
    quarters_wide: [
        "1º trimestre",
        "2º trimestre",
        "3º trimestre",
        "4º trimestre",
    ],
    medium_date: "d MMM y",
    short_time: "HH:mm",
};

const PT: DateSymbols = DateSymbols {
    months_wide: [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ],
    months_abbr: [
        "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ],
    months_abbr_standalone: [
        "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.",
        "dez.",
    ],
    months_narrow: NARROW_MONTHS,
    weekdays_wide: [
        "domingo",
        "segunda-feira",
        "terça-feira",
        "quarta-feira",
        "quinta-feira",
        "sexta-feira",
        "sábado",
    ],
    weekdays_abbr: ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."],
    weekdays_abbr_standalone: ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."],
    weekdays_short: ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."],
    weekdays_narrow: ["D", "S", "T", "Q", "Q", "S", "S"],
    am_pm: ["AM", "PM"],
    eras_abbr: ["a.C.", "d.C."],
    eras_wide: ["antes de Cristo", "depois de Cristo"],
    quarters_abbr: ["T1", "T2", "T3", "T4"],
    quarters_wide: [
        "1º trimestre",
        "2º trimestre",
        "3º trimestre",
        "4º trimestre",
    ],
    medium_date: "d 'de' MMM 'de' y",
    short_time: "HH:mm",
};

const PT_PT_DAYS: [&str; 7] = [
    "domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado",
];

const PT_PT: DateSymbols = DateSymbols {
    weekdays_abbr: PT_PT_DAYS,
    weekdays_abbr_standalone: PT_PT_DAYS,
    quarters_wide: [
        "1.º trimestre",
        "2.º trimestre",
        "3.º trimestre",
        "4.º trimestre",
    ],
    medium_date: "dd/MM/y",
    ..PT
};

const NL: DateSymbols = DateSymbols {
    months_wide: [
        "januari",
        "februari",
        "maart",
        "april",
        "mei",
        "juni",
        "juli",
        "augustus",
        "september",
        "oktober",
        "november",
        "december",
    ],
    months_abbr: [
        "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
    ],
    months_abbr_standalone: [
        "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
    ],
    months_narrow: NARROW_MONTHS,
    weekdays_wide: [
        "zondag",
        "maandag",
        "dinsdag",
        "woensdag",
        "donderdag",
        "vrijdag",
        "zaterdag",
    ],
    weekdays_abbr: ["zo", "ma", "di", "wo", "do", "vr", "za"],
    weekdays_abbr_standalone: ["zo", "ma", "di", "wo", "do", "vr", "za"],
    weekdays_short: ["zo", "ma", "di", "wo", "do", "vr", "za"],
    weekdays_narrow: ["Z", "M", "D", "W", "D", "V", "Z"],
    am_pm: ["a.m.", "p.m."],
    eras_abbr: ["v.Chr.", "n.Chr."],
    eras_wide: ["voor Christus", "na Christus"],
    quarters_abbr: ["K1", "K2", "K3", "K4"],
    quarters_wide: ["1e kwartaal", "2e kwartaal", "3e kwartaal", "4e kwartaal"],
    medium_date: "d MMM y",
    short_time: "HH:mm",
};

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        crate::values::TemplateNumber::parse(s).unwrap()
    }

    #[test]
    fn identifiers_and_week_rules() {
        assert_eq!(Locale::new("de_DE.UTF-8").identifier(), "de_DE");
        assert_eq!(Locale::new("C").identifier(), "en_US_POSIX");
        assert_eq!(Locale::new("en-GB").region(), "GB");
        assert_eq!(Locale::new("en_US_POSIX").first_weekday(), 1);
        assert_eq!(Locale::new("de_DE").first_weekday(), 2);
        assert_eq!(Locale::new("en_IN").first_weekday(), 1);
        assert_eq!(Locale::new("de").minimum_days_in_first_week(), 4);
        assert_eq!(Locale::new("pt_PT").minimum_days_in_first_week(), 4);
        assert_eq!(Locale::new("pt_PT").first_weekday(), 1);
        let env = Locale::from_env(|k| (k == "LANG").then(|| "fr_FR.UTF-8".to_string()));
        assert_eq!(env.language(), "fr");
    }

    #[test]
    fn case_mapping() {
        let en = Locale::new("en_US");
        assert_eq!(en.uppercase("straße"), "STRASSE");
        assert_eq!(en.capitalized("hello wORLD"), "Hello World");
        // Expected values from Foundation's capitalized(with:).
        assert_eq!(
            en.capitalized("don't it\u{2019}s 3rd 1st-class foo_bar o'neil"),
            "Don't It\u{2019}s 3rd 1st-Class Foo_bar O'neil"
        );
        assert_eq!(
            en.capitalized("'hello' _foo \u{2019}tis 3d x'y a''b"),
            "'Hello' _Foo \u{2019}Tis 3d X'y A''B"
        );
        assert_eq!(
            en.capitalized("hello-world foo.bar a/b (paren) e.g. 1a foo\u{B7}bar"),
            "Hello-World Foo.Bar A/B (Paren) E.G. 1a Foo\u{B7}bar"
        );
        assert_eq!(
            en.capitalized("\u{1C6}emal \u{DF}eta \u{FB01}ne"),
            "\u{1C5}emal Sseta Fine"
        );
        let tr = Locale::new("tr_TR");
        assert_eq!(tr.uppercase("istanbul"), "İSTANBUL");
        assert_eq!(tr.lowercase("ISPARTA"), "ısparta");
    }

    #[test]
    fn numbers_and_currencies() {
        let en = Locale::new("en_US");
        assert_eq!(
            en.format_number(d("1234567.891"), Some(2), None),
            "1,234,567.89"
        );
        assert_eq!(en.format_number(d("1234.5"), None, None), "1,234.5");
        assert_eq!(en.format_number(d("-2.5"), Some(0), None), "-3");
        assert_eq!(en.format_number(d("9.99"), None, Some("USD")), "$9.99");
        assert_eq!(en.format_number(d("-9.99"), None, Some("USD")), "-$9.99");
        assert_eq!(en.format_number(d("1000"), None, Some("JPY")), "¥1,000");
        assert_eq!(en.format_number(d("5"), None, Some("CHF")), "CHF\u{A0}5.00");
        assert_eq!(
            en.format_number(d("1.2345"), None, Some("KWD")),
            "KWD\u{A0}1.235"
        );
        assert_eq!(
            Locale::new("en_IN").format_number(d("1234567.5"), Some(2), Some("INR")),
            "₹12,34,567.50"
        );
        assert_eq!(
            Locale::new("en_GB").format_number(d("3"), None, Some("USD")),
            "US$3.00"
        );
        assert_eq!(
            Locale::new("de_DE").format_number(d("1234.5"), Some(2), Some("EUR")),
            "1.234,50\u{A0}€"
        );
        assert_eq!(
            Locale::new("fr_FR").format_number(d("1234.5"), Some(2), None),
            "1\u{202F}234,50"
        );
        assert_eq!(
            Locale::new("es_ES").format_number(d("1234.5"), Some(2), None),
            "1234,50"
        );
        assert_eq!(
            Locale::new("es_ES").format_number(d("12345"), None, None),
            "12.345"
        );
        assert_eq!(
            Locale::new("nl_NL").format_number(d("-1234.5"), Some(2), Some("EUR")),
            "€\u{A0}-1.234,50"
        );
        assert_eq!(
            Locale::new("pt_BR").format_number(d("1234.5"), None, Some("BRL")),
            "R$\u{A0}1.234,50"
        );
        assert!(is_common_currency_code("INR") && !is_common_currency_code("XYZ"));
    }
}
