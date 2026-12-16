// SPDX-License-Identifier: GPL-2.0

use super::*;
use crate::btree::bkey::BkeyFormatState;
use crate::btree::node::{aux_tree::AuxTreeMut, BsetTreeMut};
use crate::format::{Bkey, BkeyFormat, BkeyType, Bset};
use crate::util::vstructs::{dst_room::DstRoomIn, plain_bytes, plain_bytes_mut, Unvalidated};
use pin_init::Zeroable;

fn key_and_formats(value: &[u64]) -> (Vec<u64>, BkeyFormat, BkeyFormat) {
    let mut k = Bkey::default();
    k.set_key_type(BkeyType::set);
    k.p.inode = 7;
    k.p.offset = 11;
    k.u64s += value.len() as u8;
    let mut state = BkeyFormatState::new();
    state.add_key(&k);
    let src = state.done();
    k.p.offset += 1;
    state.add_key(&k);
    let dst = state.done();
    k.p.offset -= 1;
    assert!(src != dst);
    assert_eq!((src.key_u64s, dst.key_u64s), (1, 1));

    let mut input = vec![0u64; BKEY_U64S + value.len()];
    plain_bytes_mut(&mut input[..BKEY_U64S]).copy_from_slice(plain_bytes(&k));
    input[BKEY_U64S..].copy_from_slice(value);
    let mut packed = vec![0u64; 1 + value.len()];
    let k = BkeyP::<Unvalidated>::from_slice(&input).unwrap();
    assert!(bkey::transform(&src, &mut packed, &BKEY_FORMAT_CURRENT, k.into()));
    BkeyP::<Unvalidated>::from_slice_mut(&mut packed).unwrap()
        .set_format(KEY_FORMAT_LOCAL_BTREE as u8);
    (packed, src, dst)
}

fn append(input: &[u64], src: BkeyFormat, dst: BkeyFormat, room: usize, repack: bool) -> Vec<u64> {
    let mut src_meta = NodeMeta::zeroed();
    src_meta.set_format(src);
    let mut dst_meta = NodeMeta::zeroed();
    dst_meta.nsets = 1;
    dst_meta.set_format(dst);
    let head = size_of::<Head<Bset>>() / size_of::<u64>();
    dst_meta.set[0].end_offset = head as u16;
    let sentinel = 0xdead_beef_feed_c0de;
    let mut storage = vec![sentinel; head + room + 2];
    let mut input_words = input.to_vec();
    let input = DstRoomIn::<BkeyP<Unvalidated>, _>::from_storage(&mut input_words[..]);
    let mut set = BsetTreeMut {
        meta: &mut dst_meta,
        set: 0,
        bset: DstRoomIn::init_storage(&mut storage[1..head + room + 1]),
        aux: AuxTreeMut::None(&mut []),
    };
    set.appender().repack_key(&src_meta, unsafe { input.assume_validated() }.into(), repack);
    let written = set.bset.u64s();
    assert_eq!(set.meta.nr.live_u64s as usize, written);
    assert_eq!(set.meta.set[0].end_offset as usize, head + written);
    drop(set);
    assert_eq!(storage[0], sentinel);
    assert_eq!(storage[head + room + 1], sentinel);
    storage[head + 1..head + 1 + written].to_vec()
}

#[test]
fn repack_small_room() {
    for value in [&[][..], &[0x1234][..], &[0x1234, 0x5678][..]] {
        let (input, src, dst) = key_and_formats(value);
        for room in [3, 1, 2].into_iter().filter(|&n| n >= input.len()) {
            let out = append(&input, src, dst, room, true);
            let k = BkeyP::<Unvalidated>::from_slice(&out).unwrap();
            assert!(k.is_packed());
            assert_eq!(k.u64s(), 1 + value.len());
            assert_eq!(plain_bytes(&dst.unpack_key(k.into())), plain_bytes(&src.unpack_key(
                BkeyP::<Unvalidated>::from_slice(&input).unwrap().into())));
            assert_eq!(&out[1..], value);
        }
    }
}

#[test]
fn repack_unpacked_source_into_small_room() {
    let (input, src, dst) = key_and_formats(&[0x1234, 0x5678]);
    let mut unrepresentable = dst;
    unrepresentable.field_offset[0] = crate::types::Le64::new(8);
    let unpacked = append(&input, src, unrepresentable, BKEY_U64S + 2, true);
    let out = append(&unpacked, unrepresentable, dst, 3, true);
    assert_eq!(out, append(&input, src, dst, 3, true));
}

#[test]
fn repack_unpacked_fallback() {
    let value = [0x1234, 0x5678];
    let (input, src, mut dst) = key_and_formats(&value);
    dst.field_offset[0] = crate::types::Le64::new(8);
    let out = append(&input, src, dst, BKEY_U64S + value.len(), true);
    let k = BkeyP::<Unvalidated>::from_slice(&out).unwrap();
    assert!(!k.is_packed());
    assert_eq!(k.u64s(), BKEY_U64S + value.len());
    assert_eq!(&out[BKEY_U64S..], &value);
    let mut meta = NodeMeta::zeroed();
    meta.set_format(dst);
    assert_eq!(k.unpack(&meta).unwrap().p, src.unpack_key(
        BkeyP::<Unvalidated>::from_slice(&input).unwrap().into()).p);
}

#[test]
#[should_panic(expected = "unpacking a")]
fn repack_rejects_short_unpacked_fallback() {
    let (input, src, mut dst) = key_and_formats(&[]);
    dst.field_offset[0] = crate::types::Le64::new(8);
    append(&input, src, dst, BKEY_U64S - 1, true);
}

#[test]
#[should_panic]
fn repack_rejects_short_packed_output() {
    let (input, src, dst) = key_and_formats(&[0x1234, 0x5678]);
    append(&input, src, dst, 2, true);
}

#[test]
fn repack_copy_without_format_change() {
    let (input, src, _) = key_and_formats(&[0x1234]);
    assert_eq!(append(&input, src, src, input.len(), false), input);
}
