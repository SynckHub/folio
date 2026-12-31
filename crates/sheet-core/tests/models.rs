//! Models as banks and funds make them. Each is worked out here in another way,
//! in plain arithmetic, and must give the same.

use sheet_core::Book;
use sheet_format::{Cells, Input, TabFile};

const STATEMENTS: &str =
    include_str!("../../../crates/sheet-view/templates/three-statements.fsheet");
const BUYOUT: &str = include_str!("../../../crates/sheet-view/templates/buyout.fsheet");
const DCF: &str = include_str!("../../../crates/sheet-view/templates/dcf.fsheet");
const MERGER: &str = include_str!("../../../crates/sheet-view/templates/merger.fsheet");
const SOLAR: &str = include_str!("../../../crates/sheet-view/templates/solar-farm.fsheet");

fn open(text: &str) -> Book {
    let mut book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "a".into(),
        text: text.into(),
        ..Default::default()
    }]);
    assert_eq!(book.findings(), []);
    assert_eq!(book.text(0).unwrap(), text);
    book
}

fn number(book: &Book, place: &str) -> f64 {
    let (section, cell) = place.split_once('!').unwrap();
    let id = book.doc().named(section).unwrap().id;
    let cell = Cells::parse(cell).unwrap();
    match book.value(id, cell.row, cell.column) {
        Input::Number(number, _) => number,
        other => panic!("{place}: {other:?}"),
    }
}

fn row(book: &Book, section: &str, row: u32, columns: std::ops::RangeInclusive<u32>) -> Vec<f64> {
    columns
        .map(|column| number(book, &format!("{section}!{}", Cells::cell(row, column))))
        .collect()
}

fn type_in(book: &mut Book, place: &str, value: f64) {
    let (section, cell) = place.split_once('!').unwrap();
    let id = book.doc().named(section).unwrap().id;
    let cell = Cells::parse(cell).unwrap();
    book.change("Type", |book| {
        book.set_input(id, cell.row, cell.column, Input::Number(value, None))
    })
    .unwrap();
}

#[track_caller]
fn same(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * a.abs().max(1.), "{a} is not {b}");
}

/// Where a function that goes down crosses zero.
fn root(mut low: f64, mut high: f64, f: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..200 {
        let middle = (low + high) / 2.;
        if f(middle) > 0. {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) / 2.
}

fn irr(flows: &[f64]) -> f64 {
    root(-0.9, 10., |rate| {
        let flows = (0i32..).zip(flows);
        flows
            .map(|(year, flow)| flow / (1. + rate).powi(year))
            .sum()
    })
}

struct Statements {
    cash: Vec<f64>,
    revolver: Vec<f64>,
    net_income: Vec<f64>,
    assets: Vec<f64>,
}

fn statements(growth: f64) -> Statements {
    let growth = [growth, 0.07, 0.06, 0.05, 0.04];
    let margin = [0.42, 0.42, 0.425, 0.43, 0.43];
    let costs = [0.22, 0.22, 0.215, 0.21, 0.21];
    let investment = [0.09, 0.08, 0.06, 0.05, 0.05];
    let days = [
        [45., 60., 50.],
        [45., 60., 50.],
        [44., 58., 50.],
        [43., 56., 50.],
        [42., 55., 50.],
    ];
    let (mut revenue, mut cash, mut owed, mut stock) = (500., 25., 62., 48.);
    let (mut fixed, mut owing, mut revolver, mut loan) = (240., 40., 10., 120.);
    let mut found = Statements {
        cash: vec![],
        revolver: vec![],
        net_income: vec![],
        assets: vec![],
    };
    for year in 0..5 {
        revenue *= 1. + growth[year];
        let cost = revenue * (1. - margin[year]);
        let worn = fixed * 0.1;
        let operating = revenue - cost - revenue * costs[year] - worn;
        let new_owed = revenue * days[year][0] / 365.;
        let new_stock = cost * days[year][1] / 365.;
        let new_owing = cost * days[year][2] / 365.;
        let spent = revenue * investment[year];
        // With this net interest, what the net interest is.
        let close = |interest: f64| {
            let before_tax = operating - interest;
            let net = before_tax - before_tax.max(0.) * 0.25;
            let before =
                cash + net + worn + (owed - new_owed) + (stock - new_stock) + (new_owing - owing)
                    - spent
                    - 15.
                    - net.max(0.) * 0.3;
            let drawn = (20. - before).max(-revolver);
            let (new_cash, new_revolver) = (before + drawn, revolver + drawn);
            let debt = (revolver + loan + new_revolver + loan - 15.) / 2.;
            let paid = debt * 0.06 - (cash + new_cash) / 2. * 0.02;
            (paid, new_cash, new_revolver, net)
        };
        let interest = root(-100., 100., |interest| close(interest).0 - interest);
        let (_, new_cash, new_revolver, net) = close(interest);
        (cash, revolver, owed, stock, owing) =
            (new_cash, new_revolver, new_owed, new_stock, new_owing);
        loan -= 15.;
        fixed += spent - worn;
        found.cash.push(cash);
        found.revolver.push(revolver);
        found.net_income.push(net);
        found.assets.push(cash + owed + stock + fixed);
    }
    found
}

#[test]
fn three_statements_balance() {
    let mut book = open(STATEMENTS);
    for growth in [0.08, 0.2, -0.1] {
        type_in(&mut book, "Drivers!C2", growth);
        assert_eq!(book.findings(), []);
        let expected = statements(growth);
        for (section, line, expected) in [
            ("Balance", 2, &expected.cash),
            ("Balance", 8, &expected.revolver),
            ("Income", 12, &expected.net_income),
            ("Balance", 6, &expected.assets),
            ("Balance", 12, &expected.assets),
        ] {
            let found = row(&book, section, line, 3..=7);
            for (found, expected) in found.iter().zip(expected) {
                same(*found, *expected);
            }
        }
    }
}

/// The return and the times of the money.
fn buyout(entry: f64, exit: f64) -> (f64, f64) {
    let growth = [0.06, 0.06, 0.05, 0.05, 0.04];
    let margin = [0.2, 0.205, 0.21, 0.215, 0.22];
    let investment = [0.035, 0.035, 0.03, 0.03, 0.03];
    let price = 50. * entry;
    let equity = price * 1.02 + 10. - 50. * 5.5;
    let (mut revenue, mut senior, mut mezzanine, mut cash) = (250., 200., 75., 10.);
    let mut earned = 0.;
    for year in 0..5 {
        let before = revenue;
        revenue *= 1. + growth[year];
        earned = revenue * margin[year];
        let added = mezzanine * 0.05;
        let close = |interest: f64| {
            let profit = earned - revenue * 0.03 - interest - added;
            let net = profit - profit.max(0.) * 0.25;
            let free = net + revenue * 0.03 + added
                - revenue * investment[year]
                - (revenue - before) * 0.1;
            let agreed = f64::min(senior, 10.);
            let swept = (senior - agreed).min(cash + free - agreed - 10.).max(0.);
            let left = senior - agreed - swept;
            let paid = (senior + left) / 2. * 0.07 + (mezzanine + mezzanine + added) / 2. * 0.06;
            (paid, left, cash + free - agreed - swept)
        };
        let interest = root(0., 100., |interest| close(interest).0 - interest);
        (_, senior, cash) = close(interest);
        mezzanine += added;
    }
    let sold = earned * exit - senior - mezzanine + cash;
    (irr(&[-equity, 0., 0., 0., 0., sold]), sold / equity)
}

#[test]
fn a_buyout_repays_its_debt_and_returns() {
    let mut book = open(BUYOUT);
    let multiples = [8., 8.5, 9., 9.5, 10.];
    for (entry, exit) in [(9., 9.), (8.2, 9.7)] {
        type_in(&mut book, "Deal!B3", entry);
        type_in(&mut book, "Deal!B14", exit);
        let (rate, times) = buyout(entry, exit);
        same(number(&book, "Returns!B7"), rate);
        same(number(&book, "Returns!B8"), times);
        // Each cell of the table is the model with other inputs.
        for (line, exit) in (2..).zip(multiples) {
            let found = row(&book, "Return by multiple", line, 2..=6);
            for (found, entry) in found.iter().zip(multiples) {
                same(*found, buyout(entry, exit).0);
            }
        }
    }
}

fn worth(growth: f64, beta: f64) -> f64 {
    let equity = 0.042 + beta * 0.05 + 0.015;
    let rate: f64 = 0.7 * equity + 0.3 * 0.065 * 0.75;
    let years = [
        (0.09, 0.145, 9. - 13. - 3.1),
        (0.08, 0.15, 9.5 - 13.5 - 3.),
        (0.07, 0.155, 10. - 13. - 2.8),
        (0.05, 0.155, 10.4 - 12.5 - 2.1),
        (0.04, 0.155, 10.8 - 12. - 1.8),
    ];
    // Of every four years one is a leap year: how ACT/365 counts them.
    let days = [365., 731., 1096., 1461., 1826.];
    let (mut sales, mut value, mut last) = (210., 0., 0.);
    for ((grows, margin, others), days) in years.into_iter().zip(days) {
        sales *= 1. + grows;
        let free = sales * margin * 0.75 + others;
        let factor = (1. + rate).powf(-(days / 365. - 0.5));
        value += free * factor;
        last = free * (1. + growth) / (rate - growth) * factor;
    }
    (value + last - 85. + 22. - 4. - 6.5) / 48.
}

#[test]
fn a_company_is_worth_its_cash() {
    let book = open(DCF);
    same(number(&book, "Value!B10"), worth(0.02, 1.15));
    let growths = [0.01, 0.015, 0.02, 0.025, 0.03];
    for (line, beta) in (2..).zip([0.95, 1.05, 1.15, 1.25, 1.35]) {
        let found = row(&book, "Value by growth and beta", line, 2..=6);
        for (found, growth) in found.iter().zip(growths) {
            same(*found, worth(growth, beta));
        }
    }
}

/// The part of its earnings per share that the acquirer wins in each year.
fn merger(premium: f64, in_shares: f64, synergies: f64) -> Vec<f64> {
    let price = 40. * 10. * (1. + premium);
    let paid_in_cash = price * (1.02 - in_shares) + 60.;
    let own = f64::min(paid_in_cash, 50.);
    let interest = (paid_in_cash - own) * 0.06 + own * 0.03 - 60. * 0.055;
    let intangibles = f64::max(price - 180., 0.) * 0.3;
    let shares = 100. + price * in_shares / 24.;
    [
        (180., 34., 0.25),
        (192., 37., 0.6),
        (205., 40., 0.9),
        (218., 43., 1.),
        (231., 46., 1.),
    ]
    .map(|(acquirer, target, reached)| {
        let before_tax = synergies * reached - interest - intangibles / 10.;
        let together = (acquirer + target + 0.75 * before_tax) / shares;
        together / (acquirer / 100.) - 1.
    })
    .to_vec()
}

#[test]
fn a_merger_changes_the_earnings_per_share() {
    let mut book = open(MERGER);
    // 520 is paid for 180: of the rest 102 has a name, on which 25.5 of tax is due.
    same(number(&book, "Goodwill!B7"), 340. - 102. + 25.5);
    for (premium, in_shares, synergies) in [
        (0.3, 0.5, 20.),
        (0.45, 0., 0.),
        (0.1, 1., 35.),
        (-0.6, 1., 5.),
    ] {
        type_in(&mut book, "Deal!B6", premium);
        type_in(&mut book, "Deal!B10", in_shares);
        type_in(&mut book, "Deal!B18", synergies);
        assert_eq!(book.findings(), []);
        let expected = merger(premium, in_shares, synergies);
        for (found, expected) in row(&book, "Earnings", 21, 2..=6).iter().zip(expected) {
            same(*found, expected);
        }
        // With just the synergies that it needs, the first year wins nothing.
        let needed = number(&book, "Earnings!B25") / 0.25;
        if needed > 0. {
            same(merger(premium, in_shares, needed)[0], 0.);
        }
        let premiums = [0.2, 0.25, 0.3, 0.35, 0.4];
        for (line, part) in (2..).zip([0., 0.25, 0.5, 0.75, 1.]) {
            let found = row(&book, "Accretion by payment", line, 2..=6);
            for (found, premium) in found.iter().zip(premiums) {
                same(*found, merger(premium, part, synergies)[1]);
            }
        }
        for (line, reached) in (2..).zip([0., 10., 20., 30., 40.]) {
            let found = row(&book, "Accretion by synergies", line, 2..=6);
            for (found, premium) in found.iter().zip(premiums) {
                same(*found, merger(premium, in_shares, reached)[1]);
            }
        }
    }
}

/// The loan, the return of the owners and the least cover.
fn solar(price: f64) -> (f64, f64, f64) {
    // With this loan and this interest while it is built, what the loan is.
    let run = |loan: f64| {
        let built = (loan / 4. + (loan / 2. + loan / 4.)) * 0.058;
        let cost = 30_000. + loan * 0.015 + built;
        let (mut left, mut able) = (loan, 0.);
        let mut years = Vec::new();
        for year in 0..20 {
            let power = 52_000. * f64::powi(1. - 0.004, year);
            let inflation = f64::powi(1.02, year);
            let margin = power * price * inflation / 1000. - 640. * inflation;
            years.push(margin);
        }
        // The tax needs the interest, which needs what was repaid before.
        let mut flows = vec![-(cost - loan) * 0.4, -(cost - loan) * 0.6];
        let mut cover = f64::INFINITY;
        for (year, margin) in (0..).zip(&years) {
            let interest = left * 0.058;
            let free = margin - (margin - cost / 20. - interest).max(0.) * 0.25;
            if year < 16 {
                able += free / 1.3 * f64::powi(1.058, -(year + 1));
            }
            if year < 16 {
                left -= free / 1.3 - interest;
            }
            let paid = if year < 16 { free / 1.3 } else { 0. };
            if year < 16 {
                cover = cover.min(free / paid);
            }
            flows.push(free - paid - if year < 16 { 0. } else { interest });
        }
        (able, irr(&flows), cover)
    };
    let loan = root(0., 30_000., |loan| run(loan).0 - loan);
    let (_, rate, cover) = run(loan);
    (loan, rate, cover)
}

#[test]
fn a_solar_farm_borrows_what_it_can_repay() {
    let mut book = open(SOLAR);
    for price in [62., 58., 55.] {
        type_in(&mut book, "Terms!B5", price);
        assert_eq!(book.findings(), []);
        let (loan, rate, cover) = solar(price);
        same(number(&book, "Funding!B5"), loan);
        same(number(&book, "Funding!B11"), rate);
        same(number(&book, "Funding!B12"), cover);
        assert!(number(&book, "Funding!B13").abs() < 1e-4);
    }
}
