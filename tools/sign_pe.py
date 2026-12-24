#!/usr/bin/env python3
"""
sign_pe.py — Pure Python + cryptography PE/COFF Authenticode PKCS#7 Signer
Builds an RFC 2315 PKCS#7 SignedData (version 1) Authenticode signature
matching Microsoft PE/COFF & EDK2 AuthenticodeVerify requirements,
appends WIN_CERTIFICATE (type 0x0002), and updates PE CheckSum + Security Directory.
"""

import argparse
import hashlib
import struct
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding


def der_len(n: int) -> bytes:
    if n < 0x80:
        return bytes([n])
    b = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(b)]) + b


def der_tlv(tag: int, body: bytes) -> bytes:
    return bytes([tag]) + der_len(len(body)) + body


def der_int(v: int) -> bytes:
    if v == 0:
        return der_tlv(0x02, b"\x00")
    b = v.to_bytes((v.bit_length() + 7) // 8, "big")
    if b[0] & 0x80:
        b = b"\x00" + b
    return der_tlv(0x02, b)


def der_oid(arcs: list[int]) -> bytes:
    out = bytearray([40 * arcs[0] + arcs[1]])
    for arc in arcs[2:]:
        if arc == 0:
            out.append(0)
            continue
        chunks = []
        v = arc
        while v > 0:
            chunks.append(v & 0x7F)
            v >>= 7
        chunks.reverse()
        for i, c in enumerate(chunks):
            out.append(c | (0x80 if i < len(chunks) - 1 else 0))
    return der_tlv(0x06, bytes(out))


def parse_tlv(buf: bytes, off: int) -> tuple[int, int, int, int]:
    tag = buf[off]
    l0 = buf[off + 1]
    if l0 < 0x80:
        return tag, off + 2, l0, off + 2 + l0
    n = l0 & 0x7F
    length = int.from_bytes(buf[off + 2 : off + 2 + n], "big")
    val_off = off + 2 + n
    return tag, val_off, length, val_off + length


def extract_issuer_and_serial_der(cert_der: bytes) -> bytes:
    # Certificate ::= SEQUENCE { tbsCertificate SEQUENCE, ... }
    _, c_val, _, _ = parse_tlv(cert_der, 0)
    _, tbs_val, _, _ = parse_tlv(cert_der, c_val)
    pos = tbs_val
    # optional [0] EXPLICIT version
    if cert_der[pos] == 0xA0:
        _, _, _, pos = parse_tlv(cert_der, pos)
    # serialNumber INTEGER
    _, _, _, serial_end = parse_tlv(cert_der, pos)
    serial_tlv = cert_der[pos:serial_end]
    pos = serial_end
    # signature AlgorithmIdentifier
    _, _, _, pos = parse_tlv(cert_der, pos)
    # issuer Name
    _, _, _, issuer_end = parse_tlv(cert_der, pos)
    issuer_tlv = cert_der[pos:issuer_end]
    return der_tlv(0x30, issuer_tlv + serial_tlv)


def build_spc_indirect_data_sha256(digest: bytes) -> bytes:
    # SPC_PE_IMAGE_DATA_OBJID = 1.3.6.1.4.1.311.2.1.15
    spc_pe_image_oid = der_oid([1, 3, 6, 1, 4, 1, 311, 2, 1, 15])
    # Exact sbsign SpcPeImageData:
    #   SEQUENCE { flags BIT STRING (00), file [0] EXPLICIT [2] EXPLICIT [0] IMPLICIT "<<<Obsolete>>>" }
    obsolete_utf16be = "<<<Obsolete>>>".encode("utf-16-be")
    spc_link = der_tlv(0xA2, der_tlv(0x80, obsolete_utf16be))
    spc_pe_image_data = der_tlv(0x30, der_tlv(0x03, b"\x00") + der_tlv(0xA0, spc_link))
    spc_attr = der_tlv(0x30, spc_pe_image_oid + spc_pe_image_data)

    # SHA-256 OID = 2.16.840.1.101.3.4.2.1 with NULL param
    sha256_alg = der_tlv(0x30, der_oid([2, 16, 840, 1, 101, 3, 4, 2, 1]) + b"\x05\x00")
    digest_info = der_tlv(0x30, sha256_alg + der_tlv(0x04, digest))

    return der_tlv(0x30, spc_attr + digest_info)


def build_authenticode_pkcs7(digest: bytes, cert_path: str, key_path: str, passin: bytes | None) -> bytes:
    with open(cert_path, "rb") as f:
        cert = x509.load_pem_x509_certificate(f.read())
    with open(key_path, "rb") as f:
        priv = serialization.load_pem_private_key(f.read(), password=passin)

    cert_der = cert.public_bytes(serialization.Encoding.DER)
    issuer_and_serial = extract_issuer_and_serial_der(cert_der)

    spc_indirect_oid = der_oid([1, 3, 6, 1, 4, 1, 311, 2, 1, 4])
    spc_der = build_spc_indirect_data_sha256(digest)
    _, spc_val_off, spc_val_len, _ = parse_tlv(spc_der, 0)
    # RFC 2315 §9.1 / OpenSSL PKCS7_verify: messageDigest digests content octets without outer TLV tag+len
    spc_md = hashlib.sha256(spc_der[spc_val_off : spc_val_off + spc_val_len]).digest()

    sha256_alg = der_tlv(0x30, der_oid([2, 16, 840, 1, 101, 3, 4, 2, 1]) + b"\x05\x00")
    rsa_alg = der_tlv(0x30, der_oid([1, 2, 840, 113549, 1, 1, 1]) + b"\x05\x00")

    # AuthenticatedAttributes (DER SET OF Attribute, sorted by encoded tag+content)
    attr_content_type = der_tlv(0x30, der_oid([1, 2, 840, 113549, 1, 9, 3]) + der_tlv(0x31, spc_indirect_oid))
    attr_msg_digest = der_tlv(0x30, der_oid([1, 2, 840, 113549, 1, 9, 4]) + der_tlv(0x31, der_tlv(0x04, spc_md)))
    attrs_items = sorted([attr_content_type, attr_msg_digest])
    attrs_body = b"".join(attrs_items)
    attrs_set_der = der_tlv(0x31, attrs_body)
    attrs_implicit_0 = der_tlv(0xA0, attrs_body)

    signature = priv.sign(attrs_set_der, padding.PKCS1v15(), hashes.SHA256())

    signer_info = der_tlv(
        0x30,
        der_int(1)
        + issuer_and_serial
        + sha256_alg
        + attrs_implicit_0
        + rsa_alg
        + der_tlv(0x04, signature),
    )

    content_info_encap = der_tlv(0x30, spc_indirect_oid + der_tlv(0xA0, spc_der))
    signed_data = der_tlv(
        0x30,
        der_int(1)
        + der_tlv(0x31, sha256_alg)
        + content_info_encap
        + der_tlv(0xA0, cert_der)
        + der_tlv(0x31, signer_info),
    )

    pkcs7_signed_data_oid = der_oid([1, 2, 840, 113549, 1, 7, 2])
    return der_tlv(0x30, pkcs7_signed_data_oid + der_tlv(0xA0, signed_data))


def pe_authenticode_digest(pe: bytearray) -> tuple[bytes, int, int, bytearray]:
    if len(pe) < 0x40 or pe[0:2] != b"MZ":
        raise ValueError("Not a valid MZ/PE executable")

    e_lfanew = struct.unpack_from("<I", pe, 0x3C)[0]
    if pe[e_lfanew : e_lfanew + 4] != b"PE\x00\x00":
        raise ValueError("Missing PE header signature")

    num_sections = struct.unpack_from("<H", pe, e_lfanew + 6)[0]
    size_opt = struct.unpack_from("<H", pe, e_lfanew + 20)[0]
    opt_off = e_lfanew + 24
    magic = struct.unpack_from("<H", pe, opt_off)[0]
    if magic != 0x020B:
        raise ValueError(f"Expected PE32+ (0x020B), got {magic:#x}")

    size_of_headers = struct.unpack_from("<I", pe, opt_off + 60)[0]
    checksum_off = opt_off + 64
    num_rva_sizes = struct.unpack_from("<I", pe, opt_off + 108)[0]
    if num_rva_sizes < 5 or size_opt < 152:
        raise ValueError("PE DataDirectory too small for Security Directory")

    sec_dir_off = opt_off + 112 + 4 * 8

    orig_sec_va, orig_sec_sz = struct.unpack_from("<II", pe, sec_dir_off)
    if orig_sec_va != 0 and orig_sec_sz != 0 and orig_sec_va < len(pe):
        pe = bytearray(pe[:orig_sec_va])
        struct.pack_into("<II", pe, sec_dir_off, 0, 0)

    pad = (-len(pe)) % 8
    if pad:
        pe.extend(b"\x00" * pad)

    h = hashlib.sha256()
    h.update(pe[0:checksum_off])
    h.update(pe[checksum_off + 4 : sec_dir_off])
    h.update(pe[sec_dir_off + 8 : size_of_headers])

    sec_table_off = opt_off + size_opt
    sections = []
    for i in range(num_sections):
        off = sec_table_off + i * 40
        sz_raw, ptr_raw = struct.unpack_from("<II", pe, off + 16)
        if sz_raw > 0:
            sections.append((ptr_raw, sz_raw))
    sections.sort(key=lambda s: s[0])

    sum_hashed = size_of_headers
    for ptr_raw, sz_raw in sections:
        h.update(pe[ptr_raw : ptr_raw + sz_raw])
        sum_hashed += sz_raw

    if len(pe) > sum_hashed:
        h.update(pe[sum_hashed:])

    return h.digest(), checksum_off, sec_dir_off, pe


def compute_pe_checksum(pe: bytes, checksum_off: int) -> int:
    total = 0
    padded = pe + (b"\x00" if len(pe) % 2 else b"")
    for i in range(0, len(padded), 2):
        if i == checksum_off or i == checksum_off + 2:
            continue
        word = padded[i] | (padded[i + 1] << 8)
        total += word
        total = (total & 0xFFFF) + (total >> 16)
    total = (total & 0xFFFF) + (total >> 16)
    return (total + len(pe)) & 0xFFFFFFFF


def sign_pe(in_path: str, out_path: str, cert_path: str, key_path: str, passin: str | None = None) -> None:
    with open(in_path, "rb") as f:
        raw = bytearray(f.read())

    digest, checksum_off, sec_dir_off, pe = pe_authenticode_digest(raw)
    pw_bytes = None
    if passin is not None:
        pw_bytes = passin[5:].encode() if passin.startswith("pass:") else passin.encode()

    pkcs7_der = build_authenticode_pkcs7(digest, cert_path, key_path, pw_bytes)

    cert_len = 8 + len(pkcs7_der)
    cert_pad = (-cert_len) % 8
    dw_length = cert_len + cert_pad
    win_cert = struct.pack("<IHH", dw_length, 0x0200, 0x0002) + pkcs7_der + (b"\x00" * cert_pad)

    cert_offset = len(pe)
    struct.pack_into("<II", pe, sec_dir_off, cert_offset, dw_length)
    pe.extend(win_cert)

    cksum = compute_pe_checksum(bytes(pe), checksum_off)
    struct.pack_into("<I", pe, checksum_off, cksum)

    with open(out_path, "wb") as f:
        f.write(pe)

    print(
        f"[sign_pe] Signed {out_path}: pe_sha256={digest.hex()[:16]}... "
        f"cert_off={cert_offset:#x} cert_len={dw_length} (pkcs7={len(pkcs7_der)})"
    )


def main() -> None:
    p = argparse.ArgumentParser(description="Sign PE32+ EFI binary for UEFI Secure Boot")
    p.add_argument("--in", dest="inp", required=True)
    p.add_argument("--out", dest="out", required=True)
    p.add_argument("--cert", required=True)
    p.add_argument("--key", required=True)
    p.add_argument("--passin", default=None)
    args = p.parse_args()
    sign_pe(args.inp, args.out, args.cert, args.key, args.passin)


if __name__ == "__main__":
    main()
