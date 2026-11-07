use anyhow::{Context, Result};
use chrono::{Datelike, DateTime, TimeZone, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::exit;

fn load_session(path: &str) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        if let Some((k, v)) = line.split_once('=') { map.insert(k.trim().to_string(), v.trim().to_string()); }
    }
    Ok(map)
}

fn headers(token: &str) -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert("timeZoneId", "America/New_York".parse().unwrap());
    h.insert("accept-language", "en".parse().unwrap());
    h.insert("version", "1.0.0".parse().unwrap());
    h.insert("Content-Type", "application/json".parse().unwrap());
    h.insert("Authorization", token.parse().unwrap());
    h
}

fn fmt(dt: DateTime<Utc>) -> String { dt.format("%Y%m%dT%H%M%SZ").to_string() }

fn main() -> Result<()> {
    let _args: Vec<String> = env::args().collect();
    let bridge_dir = PathBuf::from("/var/lib/hermes/cozyla-bridge");
    let session_path = bridge_dir.join("session.env");
    let out_path = bridge_dir.join("bridge_out.json");
    let env = load_session(session_path.to_str().unwrap())?;
    if !env.contains_key("TOKEN") { eprintln!("missing TOKEN"); exit(1); }
    let base = env.get("BASE_URL").cloned().unwrap_or_else(|| "https://api.cozylacal.com/cal-server/".into());
    let client = reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(30)).build()?;
    let now = Utc::now();
    let utc_now_start = Utc.with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0).unwrap();
    let start = utc_now_start - chrono::Duration::days(1);
    let end = utc_now_start + chrono::Duration::days(14);
    let body = json!({
        "deviceUid": env.get("DEVICE_UID").cloned().unwrap_or_default(),
        "loginClient": "APP",
        "queryStartTimeUtc": fmt(start),
        "queryEndTimeUtc": fmt(end),
        "pageNum": 1,
        "pageSize": 200,
        "sorts": [{"field":"START_TIME","order":"ASC"},{"field":"CREATE_TIME","order":"ASC"}],
        "timezone": "America/New_York",
        "expandCrossDay": true,
    });
    let j: Value = client.post(format!("{}calendar/mobile/queryByTimeRange", base)).headers(headers(env.get("TOKEN").unwrap())).json(&body).send()?.json()?;
    let result = j.get("result").cloned().unwrap_or(json!({}));
    let q = format!("mealplan/groceryTab/listGroceryTabs?deviceUid={}&loginClient=APP", env.get("DEVICE_UID").cloned().unwrap_or_default());
    let tabs: Value = client.get(format!("{}{}", base, q)).headers(headers(env.get("TOKEN").unwrap())).send()?.json()?;
    let tab_list = tabs.get("result").and_then(|r| r.get("list")).and_then(|l| l.as_array()).cloned().unwrap_or_default();
    let mut groceries: HashMap<String, Value> = HashMap::new();
    for t in &tab_list {
        let tid = t.get("groceryTabId").and_then(|v| v.as_i64()).unwrap_or(0);
        let name = t.get("tabName").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = format!("mealplan/grocery/listTabGroceries?deviceUid={}&loginClient=APP&groceryTabId={}", env.get("DEVICE_UID").cloned().unwrap_or_default(), tid);
        let g: Value = client.get(format!("{}{}", base, url)).headers(headers(env.get("TOKEN").unwrap())).send()?.json()?;
        let list = g.get("result").and_then(|r| r.get("list")).cloned().unwrap_or(json!([]));
        groceries.insert(name, list);
    }
    let members = if bridge_dir.join("members.json").exists() {
        let mv: Value = serde_json::from_str(&fs::read_to_string(bridge_dir.join("members.json"))?)?;
        mv.get("result").cloned().unwrap_or(json!([]))
    } else { json!([]) };
    let out = json!({ "pulled_at": now.to_rfc3339(), "events": result, "grocery_tabs": tab_list, "groceries": groceries, "members": members, "week_pull": j });
    fs::write(&out_path, serde_json::to_string_pretty(&out)?)?;
    let mut total = 0usize; let mut local_ct = 0usize; let mut google_ct = 0usize;
    println!("📅 COZYLA WEEK");
    if let Some(map) = result.as_object() {
        let mut days: Vec<&String> = map.keys().collect(); days.sort();
        for day in days {
            let evs: Vec<Value> = map.get(day).and_then(|v| v.as_array()).map(|a| a.clone()).unwrap_or_default();
            for e in &evs {
                total += 1;
                let src = e.get("calendarSource").and_then(|v| v.as_str()).unwrap_or("");
                if src == "local" { local_ct += 1; }
                if src == "google" { google_ct += 1; }
                println!("{} {} {} | {} | {}", day, e.get("dtStart").and_then(|v| v.as_str()).unwrap_or(""), e.get("summary").and_then(|v| v.as_str()).unwrap_or(""), src, e.get("tzId").and_then(|v| v.as_str()).unwrap_or(""));
            }
        }
    }
    println!("Total events: {} (local: {}, google: {})", total, local_ct, google_ct);
    println!("🛒 GROCERIES");
    for t in &tab_list {
        let name = t.get("tabName").and_then(|v| v.as_str()).unwrap_or("");
        let items: Vec<Value> = groceries.get(name).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let pending = items.iter().filter(|it| it.get("status").and_then(|s| s.as_str()) == Some("pending")).count();
        let purchased = items.iter().filter(|it| it.get("status").and_then(|s| s.as_str()) == Some("purchased")).count();
        println!("{}: {} items ({} pending, {} purchased)", name, items.len(), pending, purchased);
        for it in items.iter().filter(|it| it.get("status").and_then(|s| s.as_str()) == Some("pending")) {
            println!("  - {}", it.get("groceryName").and_then(|v| v.as_str()).unwrap_or(""));
        }
    }
    println!("Saved to {}", out_path.display());
    Ok(())
}
