use std::ffi::OsStr;

use std::os::windows::ffi::OsStrExt;

pub(crate) fn eq_ignore_case(a: &OsStr, b: &OsStr) -> bool {
    uppercase_units(a) == uppercase_units(b)
}

fn uppercase_units(value: &OsStr) -> Vec<u32> {
    char::decode_utf16(value.encode_wide())
        .flat_map(|decoded| match decoded {
            Ok(character) => {
                let mut uppercase = character.to_uppercase();
                match (uppercase.next(), uppercase.next()) {
                    (Some(uppercase), None)
                        if character.len_utf16() == 1 && uppercase.len_utf16() == 1 =>
                    {
                        vec![u32::from(uppercase)]
                    }
                    _ => vec![u32::from(character)],
                }
            }
            Err(error) => vec![u32::from(error.unpaired_surrogate())],
        })
        .collect()
}
