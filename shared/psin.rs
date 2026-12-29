//! GTA VI PSIN files with a final 20-byte CHKS section.

pub fn finish_psin(out: &mut [u8]) {
    let n = out.len();
    out[n - 12..n - 4].fill(0);
    let mut sum = 0x3fac7125u32;
    for &x in out.iter() {
        sum = sum.wrapping_add(x as i8 as u32).wrapping_mul(0x401);
        sum ^= sum >> 6
    }
    sum = sum.wrapping_mul(9);
    out[n - 12..n - 8].copy_from_slice(&(n as u32).to_be_bytes());
    out[n - 8..n - 4].copy_from_slice(&(sum ^ (sum >> 11)).wrapping_mul(0x8001).to_be_bytes());
}
