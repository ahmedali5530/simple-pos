//! Packed string return: high 32 bits = ptr, low 32 bits = len (little-endian machine).

pub fn pack_ptr_len(ptr: u32, len: u32) -> i64 {
    ((ptr as i64) << 32) | (len as i64 & 0xffff_ffff)
}

pub fn unpack_ptr_len(packed: i64) -> (u32, u32) {
    let ptr = ((packed as u64) >> 32) as u32;
    let len = (packed as u64) as u32;
    (ptr, len)
}
