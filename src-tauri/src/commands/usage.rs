//! The usage page: this month's credits, the last months' totals, and Tachyon's restriction.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::app::App;

/// Months of usage history shown.
const USAGE_MONTHS: i32 = 6;

/// This month's credits, the last months' totals, and whether Tachyon restricts the user.
#[tauri::command]
pub async fn usage(app: AppHandle) -> Result<Value, crate::problem::Problem> {
    let tachyon = app.state::<App>().proxy.tachyon();
    let mut months = last_months(chrono::Local::now().date_naive(), USAGE_MONTHS);
    let monthly = async {
        let path = |first: &str, last: &str| {
            format!("/credits/me/monthly-usage/features?startMonth={first}&endMonth={last}&amountType=billable")
        };
        let last = months[months.len() - 1].clone();
        match tachyon.workspace_get(&path(&months[0], &last)).await {
            // Tachyon only looks back so far: "startMonth must be 2026-06 or later".
            Err(e) if earliest_month(&e.message).is_some() => {
                let earliest = earliest_month(&e.message).unwrap_or_default();
                months.retain(|m| *m >= earliest);
                tachyon.workspace_get(&path(&earliest, &last)).await
            }
            other => other,
        }
    };
    let (summary, monthly, restriction) = tokio::join!(
        tachyon.workspace_get("/credits/me/usage-summary"),
        monthly,
        tachyon.workspace_get("/credits/restriction"),
    );
    let error = |e: crate::tachyon::TachyonError| e.problem();
    let monthly = monthly.map_err(error)?;
    Ok(json!({
        "summary": summary.map_err(error)?,
        "months": by_month(&months, &monthly),
        "restriction": restriction.map_err(error)?,
    }))
}

/// "... startMonth must be 2026-06 or later ..." -> "2026-06".
fn earliest_month(message: &str) -> Option<String> {
    const LEAD: &str = "startMonth must be ";
    let start = message.find(LEAD)? + LEAD.len();
    let month = message.get(start..start + 7)?;
    let digits = month.chars().filter(char::is_ascii_digit).count();
    (digits == 6 && month.as_bytes()[4] == b'-' && message[start + 7..].starts_with(" or later")).then(|| month.into())
}

/// The `count` months up to `today`'s, oldest first: "2026-05" ... "2026-10".
fn last_months(today: chrono::NaiveDate, count: i32) -> Vec<String> {
    use chrono::Datelike;
    let now = today.year() * 12 + today.month0() as i32;
    (0..count).rev().map(|back| now - back).map(|m| format!("{:04}-{:02}", m / 12, m % 12 + 1)).collect()
}

/// Tachyon's {features: [{referenceType, amounts: [{month, amount}]}]} as one total per month:
/// the window shows what a month cost, not which feature it went to.
fn by_month(months: &[String], data: &Value) -> Vec<Value> {
    months
        .iter()
        .map(|month| {
            let total: f64 = data["features"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|feature| feature["amounts"].as_array().into_iter().flatten())
                .filter(|a| a["month"].as_str() == Some(month))
                .filter_map(|a| a["amount"].as_f64())
                .sum();
            json!({"month": month, "total": total})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_cross_the_year() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 2, 15).unwrap();
        assert_eq!(last_months(day, 6), ["2025-09", "2025-10", "2025-11", "2025-12", "2026-01", "2026-02"]);
    }

    #[test]
    fn earliest_month_is_read_from_the_refusal() {
        let refusal = "startMonth must be 2026-06 or later (start=2026-05)";
        assert_eq!(earliest_month(refusal).as_deref(), Some("2026-06"));
        assert_eq!(earliest_month("Bad Request"), None);
        assert_eq!(earliest_month("startMonth must be soon or later"), None);
    }

    #[test]
    fn usage_is_summed_by_month() {
        let data = json!({
            "months": [{"month": "2026-09"}, {"month": "2026-10"}],
            "features": [
                {"referenceType": "agent", "amounts": [{"month": "2026-09", "amount": 18.5}, {"month": "2026-10", "amount": 2.0}], "total": 20.5},
                {"referenceType": "minutes", "amounts": [{"month": "2026-10", "amount": 1.0}], "total": 1.0},
            ],
        });
        let months = ["2026-08".to_string(), "2026-09".to_string(), "2026-10".to_string()];
        assert_eq!(
            by_month(&months, &data),
            [
                json!({"month": "2026-08", "total": 0.0}),
                json!({"month": "2026-09", "total": 18.5}),
                json!({"month": "2026-10", "total": 3.0}),
            ]
        );
    }
}
