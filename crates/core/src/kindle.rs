//! [`calibre`] 提供外部转换；[`inspect`] 只读检查单目录 PalmDB BOOKMOBI 的记录范围和分版元数据，
//! 不解压或校验正文、资源，不处理 DRM。检查通过不代表全书可读。

pub mod calibre;

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum KindleFormat {
    /// 旧版 MOBI 家族（首头版本 1–7，不一定是 7）。
    Mobi7,
    Kf8,
    Dual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindleInfo {
    pub format: KindleFormat,
    pub record_count: u16,
    /// 首个 MOBI 头声明的版本。
    pub mobi_version: u32,
    /// 从零开始的记录号；单 KF8 为 Some(0)，旧版为 None。
    pub kf8_header_record: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindleError {
    NotBookMobi,
    InvalidDirectory,
    InvalidHeader,
    UnsupportedVersion(u32),
    InvalidExth,
    InconsistentBoundary,
}

impl fmt::Display for KindleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotBookMobi => "不是 PalmDB BOOKMOBI 文件",
            Self::InvalidDirectory => "PalmDB 记录目录无效或不支持",
            Self::InvalidHeader => "MOBI 头或正文记录范围无效",
            Self::UnsupportedVersion(v) => return write!(f, "不支持的 MOBI 版本 {v}"),
            Self::InvalidExth => "EXTH 结构无效",
            Self::InconsistentBoundary => "EXTH 121、BOUNDARY 与 KF8 头不一致",
        })
    }
}

impl std::error::Error for KindleError {}

// 调用方先验证所属结构的最小长度；偏移均相对于该结构，而非整个文件。
fn be32(data: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]])
}

/// 仅按容器内容识别版本。线性检查记录目录，不复制记录或按文件中的长度分配内存。
pub fn inspect(bytes: &[u8]) -> Result<KindleInfo, KindleError> {
    use KindleError::{InconsistentBoundary, InvalidDirectory, InvalidHeader};

    if bytes.get(60..68) != Some(b"BOOKMOBI") {
        return Err(KindleError::NotBookMobi);
    }
    // 不接受资源数据库（不同的目录项布局）或链式记录目录。
    if bytes.len() < 78 || bytes[33] & 1 != 0 || be32(bytes, 72) != 0 {
        return Err(InvalidDirectory);
    }
    let record_count = u16::from_be_bytes([bytes[76], bytes[77]]);
    let directory_end = 78 + usize::from(record_count) * 8;
    let offset = |i: u16| be32(bytes, 78 + usize::from(i) * 8) as usize;
    if record_count == 0 || directory_end > bytes.len() || offset(0) < directory_end {
        return Err(InvalidDirectory);
    }
    let record = |i: u16| {
        if i >= record_count {
            return Err(InvalidDirectory);
        }
        let end = if i + 1 == record_count {
            bytes.len()
        } else {
            offset(i + 1)
        };
        bytes
            .get(offset(i)..end)
            .filter(|r| !r.is_empty())
            .ok_or(InvalidDirectory)
    };

    let first = header(record(0)?)?;
    let mut boundary = None;
    for i in 1..record_count {
        // 只认独占一条记录的标记，不在正文内搜索字符串。
        if record(i)? == b"BOUNDARY" && boundary.replace(i).is_some() {
            return Err(InconsistentBoundary);
        }
    }
    if first.text_records >= boundary.unwrap_or(record_count) {
        return Err(InvalidHeader);
    }
    let (format, kf8_header_record) = match (boundary, first.kf8_index) {
        (None, None) if first.version == 8 => (KindleFormat::Kf8, Some(0)),
        (None, None) => (KindleFormat::Mobi7, None),
        (Some(marker), Some(index)) if first.version < 8 => {
            // EXTH 121 指向标记后的 KF8 头，而非标记本身。
            let next = marker + 1;
            if next >= record_count || index != u32::from(next) {
                return Err(InconsistentBoundary);
            }
            let second = header(record(next)?)?;
            if second.version != 8 || second.kf8_index.is_some() {
                return Err(InconsistentBoundary);
            }
            if second.text_records >= record_count - next {
                return Err(InvalidHeader);
            }
            (KindleFormat::Dual, Some(next))
        }
        _ => return Err(InconsistentBoundary),
    };
    Ok(KindleInfo {
        format,
        record_count,
        mobi_version: first.version,
        kf8_header_record,
    })
}

struct Header {
    version: u32,
    text_records: u16,
    kf8_index: Option<u32>,
}

fn header(record: &[u8]) -> Result<Header, KindleError> {
    use KindleError::InvalidHeader;

    // 16 字节 PalmDOC 头之后是 MOBI；声明长度包含 MOBI 标识，不含 PalmDOC。
    let mobi = record.get(16..).ok_or(InvalidHeader)?;
    if mobi.len() < 24 || !mobi.starts_with(b"MOBI") {
        return Err(InvalidHeader);
    }
    let len = be32(mobi, 4) as usize;
    let version = be32(mobi, 20);
    if len < 24 || len > mobi.len() || (version == 8 && len < 116) {
        return Err(InvalidHeader);
    }
    if !(1..=8).contains(&version) {
        return Err(KindleError::UnsupportedVersion(version));
    }
    // 早期短头可能没有 EXTH flags 字段。
    let kf8_index = if len >= 116 && be32(mobi, 112) & 0x40 != 0 {
        exth_index(&mobi[len..])?
    } else {
        None
    };
    Ok(Header {
        version,
        text_records: u16::from_be_bytes([record[8], record[9]]),
        kf8_index,
    })
}

fn exth_index(data: &[u8]) -> Result<Option<u32>, KindleError> {
    use KindleError::InvalidExth;

    if data.len() < 12 || !data.starts_with(b"EXTH") {
        return Err(InvalidExth);
    }
    let mut entries = data.get(12..be32(data, 4) as usize).ok_or(InvalidExth)?;
    let mut index = None;
    for _ in 0..be32(data, 8) {
        if entries.len() < 8 {
            return Err(InvalidExth);
        }
        let size = be32(entries, 4) as usize;
        if size < 8 || size > entries.len() {
            return Err(InvalidExth);
        }
        if be32(entries, 0) == 121 {
            if size != 12 || index.is_some() {
                return Err(InvalidExth);
            }
            index = Some(be32(entries, 8));
        }
        entries = &entries[size..];
    }
    // 有些生成器把 4 字节对齐的填充算进 EXTH 长度；全 1 表示无第二头。
    if entries.len() > 3 {
        return Err(InvalidExth);
    }
    Ok(index.filter(|&i| i != u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use KindleError::*;

    fn put(data: &mut [u8], at: usize, value: u32) {
        data[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn database(records: &[&[u8]]) -> Vec<u8> {
        let mut db = vec![0; 78 + records.len() * 8 + 2];
        db[60..68].copy_from_slice(b"BOOKMOBI");
        db[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
        for (i, record) in records.iter().enumerate() {
            let start = db.len() as u32;
            put(&mut db, 78 + i * 8, start);
            db.extend_from_slice(record);
        }
        db
    }

    fn mobi(version: u32, indices: &[u32]) -> Vec<u8> {
        let mut h = vec![0; 16 + 264];
        h[16..20].copy_from_slice(b"MOBI");
        put(&mut h, 20, 264);
        put(&mut h, 36, version);
        if !indices.is_empty() {
            put(&mut h, 128, 0x40);
            h.extend_from_slice(b"EXTH");
            let count = indices.len() as u32;
            h.extend_from_slice(&(12 + count * 12).to_be_bytes());
            h.extend_from_slice(&count.to_be_bytes());
            for &index in indices {
                for field in [121, 12, index] {
                    h.extend_from_slice(&field.to_be_bytes());
                }
            }
        }
        h
    }

    #[test]
    fn single_formats_and_sentinel() {
        let old = inspect(&database(&[&mobi(6, &[]), b"xBOUNDARY"])).unwrap();
        assert_eq!(old.format, KindleFormat::Mobi7);
        assert_eq!(old.kf8_header_record, None);
        let kf8 = inspect(&database(&[&mobi(8, &[u32::MAX])])).unwrap();
        assert_eq!(kf8.format, KindleFormat::Kf8);
        assert_eq!(kf8.kf8_header_record, Some(0));
    }

    #[test]
    fn dual_and_every_truncated_prefix() {
        let mut first = mobi(6, &[3]);
        first[9] = 1;
        let db = database(&[&first, b"x", b"BOUNDARY", &mobi(8, &[])]);
        assert_eq!(
            inspect(&db),
            Ok(KindleInfo {
                format: KindleFormat::Dual,
                record_count: 4,
                mobi_version: 6,
                kf8_header_record: Some(3),
            })
        );
        for i in 0..db.len() {
            assert!(inspect(&db[..i]).is_err(), "prefix {i}");
        }
    }

    #[test]
    fn rejects_invalid_directories() {
        assert_eq!(inspect(&[0; 128]), Err(NotBookMobi));
        assert_eq!(inspect(&database(&[])), Err(InvalidDirectory));
        let db = database(&[&mobi(6, &[]), b"a", b"b"]);
        for (at, value) in [(72, 1), (78, 90), (94, be32(&db, 86)), (94, u32::MAX)] {
            let mut bad = db.clone();
            put(&mut bad, at, value);
            assert_eq!(inspect(&bad), Err(InvalidDirectory));
        }
    }

    #[test]
    fn headers_and_exth_must_fit_their_own_record() {
        let unknown = database(&[&mobi(9, &[])]);
        assert_eq!(inspect(&unknown), Err(UnsupportedVersion(9)));
        for len in [23, 265, u32::MAX] {
            let mut h = mobi(6, &[]);
            put(&mut h, 20, len);
            assert_eq!(inspect(&database(&[&h, b"x"])), Err(InvalidHeader));
        }
        let mut first = mobi(6, &[2]);
        let last = first.pop().unwrap();
        assert_eq!(inspect(&database(&[&first, &[last]])), Err(InvalidExth));
        for (at, value) in [(4, 11), (8, u32::MAX), (16, 0), (16, 11), (16, u32::MAX)] {
            let mut h = mobi(6, &[2]);
            put(&mut h, 280 + at, value);
            assert_eq!(inspect(&database(&[&h])), Err(InvalidExth));
        }
        assert_eq!(inspect(&database(&[&mobi(6, &[2, 2])])), Err(InvalidExth));
    }

    #[test]
    fn rejects_conflicting_dual_metadata() {
        let first = mobi(6, &[2]);
        let second = mobi(8, &[]);
        for db in [
            database(&[&first, b"x", &second]),
            database(&[&mobi(6, &[]), b"BOUNDARY", &second]),
            database(&[&mobi(6, &[1]), b"BOUNDARY", &second]),
            database(&[&first, b"BOUNDARY"]),
            database(&[&first, b"BOUNDARY", &second, b"BOUNDARY"]),
            database(&[&first, b"BOUNDARY", &mobi(7, &[])]),
            database(&[&first, b"BOUNDARY", &mobi(8, &[2])]),
            database(&[&mobi(8, &[2]), b"BOUNDARY", &second]),
        ] {
            assert_eq!(inspect(&db), Err(InconsistentBoundary));
        }
    }

    #[test]
    fn rejects_text_records_crossing_boundary_or_eof() {
        for (old_count, new_count) in [(1, 0), (0, 1)] {
            let mut first = mobi(6, &[2]);
            let mut second = mobi(8, &[]);
            first[9] = old_count;
            second[9] = new_count;
            let db = database(&[&first, b"BOUNDARY", &second]);
            assert_eq!(inspect(&db), Err(InvalidHeader));
        }
    }
}
