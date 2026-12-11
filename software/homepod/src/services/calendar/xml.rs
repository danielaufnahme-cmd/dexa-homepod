//! Small XML helpers for CalDAV multistatus responses.

use url::Url;

pub(super) fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#13;", "\r")
}

/// Extract inner XML of all elements whose local tag name matches `local_name` (namespace-agnostic).
pub(super) fn extract_xml_elements(xml: &str, local_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let target = local_name.to_ascii_lowercase();
    let mut pos = 0usize;

    while pos < lower.len() {
        let Some(lt_rel) = lower[pos..].find('<') else {
            break;
        };
        let start = pos + lt_rel;
        if lower[start..].starts_with("</") || lower[start..].starts_with("<?") {
            pos = start + 2;
            continue;
        }
        let Some(gt_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_header = &lower[start + 1..start + gt_rel];
        let tag_token = tag_header.split_whitespace().next().unwrap_or("");
        let tag_local = tag_token
            .rsplit(':')
            .next()
            .unwrap_or(tag_token)
            .trim_end_matches('/');

        if tag_local == target {
            if tag_header.trim_end().ends_with('/') {
                out.push(String::new());
                pos = start + gt_rel + 1;
                continue;
            }
            let content_start = start + gt_rel + 1;
            // Find matching closing tag </...local_name>
            let mut search = content_start;
            let mut end_idx = None;
            while search < lower.len() {
                let Some(close_rel) = lower[search..].find("</") else {
                    break;
                };
                let cstart = search + close_rel;
                let Some(cgt_rel) = lower[cstart..].find('>') else {
                    break;
                };
                let ctag = lower[cstart + 2..cstart + cgt_rel].trim();
                let clocal = ctag.rsplit(':').next().unwrap_or(ctag);
                if clocal == target {
                    end_idx = Some((cstart, cstart + cgt_rel + 1));
                    break;
                }
                search = cstart + 2;
            }
            if let Some((inner_end, next_pos)) = end_idx {
                out.push(xml[content_start..inner_end].to_string());
                pos = next_pos;
                continue;
            }
        }
        pos = start + gt_rel + 1;
    }
    out
}

pub(super) fn resolve_href(base_url: &str, raw_href: &str) -> Option<String> {
    let clean = unescape_xml(raw_href.trim());
    if clean.is_empty() {
        return None;
    }
    if let Ok(base) = Url::parse(base_url) {
        if let Ok(joined) = base.join(&clean) {
            return Some(joined.to_string());
        }
    }
    if clean.starts_with("http://") || clean.starts_with("https://") {
        Some(clean)
    } else {
        None
    }
}

pub(super) fn extract_nested_href(xml: &str, wrapper_tag: &str, base_url: &str) -> Option<String> {
    for inner in extract_xml_elements(xml, wrapper_tag) {
        if let Some(href) = extract_direct_href(&inner, base_url) {
            return Some(href);
        }
    }
    None
}

pub(super) fn extract_direct_href(xml: &str, base_url: &str) -> Option<String> {
    for h in extract_xml_elements(xml, "href") {
        if let Some(resolved) = resolve_href(base_url, &h) {
            return Some(resolved);
        }
    }
    None
}

pub(super) fn has_calendar_resourcetype(response_xml: &str) -> bool {
    for rt in extract_xml_elements(response_xml, "resourcetype") {
        let lower = rt.to_ascii_lowercase();
        let is_cal = lower.contains(":calendar") || lower.contains("<calendar");
        let is_sched = lower.contains("schedule-inbox") || lower.contains("schedule-outbox");
        if is_cal && !is_sched {
            return true;
        }
    }
    false
}

pub(super) fn supports_vevent(response_xml: &str) -> bool {
    let sets = extract_xml_elements(response_xml, "supported-calendar-component-set");
    if sets.is_empty() {
        return true;
    }
    sets.iter()
        .any(|s| s.to_ascii_uppercase().contains("VEVENT"))
}
