//! Read-only questions to local app data, using Windows' built-in SQLite (winsqlite3.dll, part of Windows 10 and
//! 11): nothing to install.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;

#[link(name = "winsqlite3", kind = "raw-dylib")]
extern "system" {
    fn sqlite3_open_v2(filename: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, bytes: c_int, stmt: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut c_void, index: c_int, value: i64) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_count(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_char;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
}

/// Every row of a question, each value as text ("" for none). `arg` fills "?1". Blocks while the file is read
/// (milliseconds for a browser's history). The file is opened for writing too, though nothing is written by us:
/// that's what lets SQLite fold in the "-wal" file lying beside a copy.
pub(crate) fn read(file: &Path, sql: &str, arg: Option<i64>) -> Result<Vec<Vec<String>>, String> {
    let name = CString::new(file.to_string_lossy().as_bytes()).map_err(|_| "a bad file name".to_string())?;
    let sql = CString::new(sql).map_err(|_| "a bad query".to_string())?;
    let mut rows = Vec::new();
    // SAFETY: every pointer handed over is a null-terminated string or an out-value that outlives its call; the
    // statement and the database are closed on every path; text is copied before the next step frees it.
    unsafe {
        let mut db = std::ptr::null_mut();
        if sqlite3_open_v2(name.as_ptr(), &mut db, 0x2, std::ptr::null()) != 0 {
            sqlite3_close(db);
            return Err("can't open the database".into());
        }
        let mut st = std::ptr::null_mut();
        if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) != 0 {
            let msg = sqlite3_errmsg(db);
            let msg = if msg.is_null() { "bad query".to_string() } else { CStr::from_ptr(msg).to_string_lossy().into_owned() };
            sqlite3_close(db);
            return Err(msg);
        }
        if let Some(arg) = arg {
            sqlite3_bind_int64(st, 1, arg);
        }
        let cols = sqlite3_column_count(st);
        let mut status;
        loop {
            status = sqlite3_step(st);
            if status != 100 {
                break; // (100: a row)
            }
            let mut row = Vec::with_capacity(cols as usize);
            for i in 0..cols {
                let text = sqlite3_column_text(st, i);
                row.push(if text.is_null() { String::new() } else { CStr::from_ptr(text).to_string_lossy().into_owned() });
            }
            rows.push(row);
        }
        sqlite3_finalize(st);
        sqlite3_close(db);
        if status != 101 {
            return Err("Incomplete database read".into());
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_went_wrong() {
        let dir = std::env::temp_dir().join(format!("pixo-search-sqlite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        // (an empty file is an empty database)
        let db = dir.join("été.db");
        std::fs::write(&db, b"").expect("file");
        assert_eq!(read(&db, "SELECT 1, 'é', NULL, ?1", Some(7)), Ok(vec![vec!["1".to_string(), "é".into(), String::new(), "7".into()]]));
        assert!(read(&db, "SELECT x FROM nothing", None).is_err_and(|e| e.contains("nothing")));
        std::fs::write(&db, b"not a database, not at all, however long this goes on for").expect("file");
        assert!(read(&db, "SELECT 1 FROM sqlite_master", None).is_err());
        assert!(read(&dir.join("missing").join("x.db"), "SELECT 1", None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
