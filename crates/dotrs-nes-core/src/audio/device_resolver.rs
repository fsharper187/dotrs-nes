use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs_audio::{AudioDeviceInfo, DeviceSelector};

use super::device_list::format_speaker_list;

/// 出力デバイス指定の解決結果です。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSpeaker {
    pub selector: DeviceSelector,
    pub display_name: String,
    pub device_id: Option<String>,
    pub list_index: Option<usize>,
    pub is_explicit: bool,
}

/// 出力デバイス指定の解決失敗理由です。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeakerResolveError {
    EmptySpec,
    IndexOutOfRange {
        index: usize,
        count: usize,
    },
    NotFound {
        spec: String,
    },
    AmbiguousMatch {
        spec: String,
        candidates: Vec<String>,
    },
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return false;
    }
    let limit = h.len().saturating_sub(n.len());
    let mut i = 0usize;
    while i <= limit {
        let end = i.saturating_add(n.len());
        if let Some(slice) = h.get(i..end)
            && slice.eq_ignore_ascii_case(n)
        {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

fn parse_decimal_index(text: &str) -> Option<usize> {
    let mut value = 0usize;
    for b in text.bytes() {
        if !b.is_ascii_digit() {
            return None;
        }
        let digit = (b.saturating_sub(b'0')) as usize;
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

fn make_resolved(info: &AudioDeviceInfo, index: usize, is_explicit: bool) -> ResolvedSpeaker {
    ResolvedSpeaker {
        selector: DeviceSelector::from_id(info.id().clone()),
        display_name: String::from(info.name()),
        device_id: Some(String::from(info.id().as_str())),
        list_index: Some(index),
        is_explicit,
    }
}

fn resolve_default(devices: &[AudioDeviceInfo]) -> ResolvedSpeaker {
    for (idx, info) in devices.iter().enumerate() {
        if info.is_default() {
            return make_resolved(info, idx, false);
        }
    }
    ResolvedSpeaker {
        selector: DeviceSelector::SystemDefault,
        display_name: String::from("Default"),
        device_id: None,
        list_index: None,
        is_explicit: false,
    }
}

fn format_candidate(index: usize, info: &AudioDeviceInfo) -> String {
    format!("[{index}] {} (id: {})", info.name(), info.id().as_str())
}

/// 5 段の決定論ルールで出力スピーカー指定文字列を解決します。
///
/// 解決順序:
/// 1. 省略または `"default"`（ASCII 大小文字無視）
/// 2. 10 進インデックス番号
/// 3. `AudioDeviceId` 完全一致
/// 4. 表示名完全一致（ASCII 大小文字無視）
/// 5. 表示名または ID の部分一致（ASCII 大小文字無視）
pub fn resolve_output_device(
    spec: Option<&str>,
    devices: &[AudioDeviceInfo],
) -> Result<ResolvedSpeaker, SpeakerResolveError> {
    let Some(raw) = spec else {
        return Ok(resolve_default(devices));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SpeakerResolveError::EmptySpec);
    }
    if trimmed.eq_ignore_ascii_case("default") {
        return Ok(resolve_default(devices));
    }

    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let Some(index) = parse_decimal_index(trimmed) else {
            return Err(SpeakerResolveError::IndexOutOfRange {
                index: usize::MAX,
                count: devices.len(),
            });
        };
        if let Some(info) = devices.get(index) {
            return Ok(make_resolved(info, index, true));
        }
        return Err(SpeakerResolveError::IndexOutOfRange {
            index,
            count: devices.len(),
        });
    }

    for (idx, info) in devices.iter().enumerate() {
        if info.id().as_str() == trimmed {
            return Ok(make_resolved(info, idx, true));
        }
    }

    let mut exact_matches: Vec<(usize, &AudioDeviceInfo)> = Vec::new();
    for (idx, info) in devices.iter().enumerate() {
        if info.name().eq_ignore_ascii_case(trimmed) {
            exact_matches.push((idx, info));
        }
    }
    if let Some(&(idx, info)) = exact_matches.first()
        && exact_matches.len() == 1
    {
        return Ok(make_resolved(info, idx, true));
    }
    if exact_matches.len() > 1 {
        let candidates = exact_matches
            .into_iter()
            .map(|(idx, info)| format_candidate(idx, info))
            .collect();
        return Err(SpeakerResolveError::AmbiguousMatch {
            spec: String::from(trimmed),
            candidates,
        });
    }

    let mut partial_matches: Vec<(usize, &AudioDeviceInfo)> = Vec::new();
    for (idx, info) in devices.iter().enumerate() {
        if contains_ascii_ci(info.name(), trimmed) || contains_ascii_ci(info.id().as_str(), trimmed)
        {
            partial_matches.push((idx, info));
        }
    }
    match partial_matches.len() {
        0 => Err(SpeakerResolveError::NotFound {
            spec: String::from(trimmed),
        }),
        1 => {
            if let Some(&(idx, info)) = partial_matches.first() {
                Ok(make_resolved(info, idx, true))
            } else {
                Err(SpeakerResolveError::NotFound {
                    spec: String::from(trimmed),
                })
            }
        }
        _ => {
            let candidates = partial_matches
                .into_iter()
                .map(|(idx, info)| format_candidate(idx, info))
                .collect();
            Err(SpeakerResolveError::AmbiguousMatch {
                spec: String::from(trimmed),
                candidates,
            })
        }
    }
}

/// 解決エラーの日本語説明に利用可能スピーカー一覧ヒントを付与します。
pub fn format_resolve_error_with_hint(
    err: &SpeakerResolveError,
    devices: &[AudioDeviceInfo],
) -> String {
    let body = match err {
        SpeakerResolveError::EmptySpec => String::from("出力デバイス指定が空文字列です"),
        SpeakerResolveError::IndexOutOfRange { index, count } => {
            format!("出力デバイス番号 {index} は範囲外です（利用可能件数: {count} 件）")
        }
        SpeakerResolveError::NotFound { spec } => {
            format!("指定された出力デバイスが見つかりません: \"{spec}\"")
        }
        SpeakerResolveError::AmbiguousMatch { spec, candidates } => {
            let joined = candidates.join(", ");
            format!("指定文字列 \"{spec}\" に複数の出力デバイスが一致しました: {joined}")
        }
    };
    let hint = format_speaker_list(devices);
    format!("{body}\n{hint}")
}
