//! 构建脚本：把 assets/g304ctl.ico 编译成一个 COFF 资源对象（.rsrc 段），
//! 通过 `cargo:rustc-link-arg` 交给链接器，使 exe 自带应用图标资源
//! （资源管理器文件图标、任务栏/Alt+Tab、窗口图标都由它提供）。
//!
//! 之所以自己生成而不调用 windres/llvm-rc：本机 GNU 工具链没有附带资源编译器，
//! 手写 COFF 对象零依赖、跨机器可复现。

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const LANG_ZH_CN: u16 = 0x0804; // 2052，资源语言标识（任意固定值均可）
const REL_AMD64_ADDR32NB: u16 = 3;

fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

struct IcoEntry {
    w: u8,
    h: u8,
    colors: u8,
    reserved: u8,
    planes: u16,
    bits: u16,
    data: Vec<u8>,
}

fn parse_ico(ico: &[u8]) -> Vec<IcoEntry> {
    assert!(ico.len() >= 6, "g304ctl.ico 太小");
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let kind = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert_eq!(reserved, 0, "ICO 头保留字段应为 0");
    assert_eq!(kind, 1, "ICO 类型应为 1（图标）");
    assert!(count > 0 && 6 + count * 16 <= ico.len(), "ICO 目录无效");
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + i * 16;
        let w = ico[off];
        let h = ico[off + 1];
        let colors = ico[off + 2];
        let res = ico[off + 3];
        let planes = u16::from_le_bytes([ico[off + 4], ico[off + 5]]);
        let bits = u16::from_le_bytes([ico[off + 6], ico[off + 7]]);
        let bytes = u32::from_le_bytes([ico[off + 8], ico[off + 9], ico[off + 10], ico[off + 11]]) as usize;
        let img_off =
            u32::from_le_bytes([ico[off + 12], ico[off + 13], ico[off + 14], ico[off + 15]]) as usize;
        assert!(img_off + bytes <= ico.len(), "ICO 图像数据越界");
        out.push(IcoEntry {
            w,
            h,
            colors,
            reserved: res,
            planes,
            bits,
            data: ico[img_off..img_off + bytes].to_vec(),
        });
    }
    out
}

/// 生成包含 RT_ICON（每个尺寸一条）与 RT_GROUP_ICON（ID=1）的 COFF 对象。
fn build_resource_object(ico: &[u8]) -> Vec<u8> {
    let icons = parse_ico(ico);
    let n = icons.len();

    // GRPICONDIR：reserved(2) type(2) count(2) + count * GRPICONDIRENTRY(14)
    let mut group = Vec::with_capacity(6 + n * 14);
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(n as u16).to_le_bytes());
    for (i, e) in icons.iter().enumerate() {
        group.push(e.w);
        group.push(e.h);
        group.push(e.colors);
        group.push(e.reserved);
        group.extend_from_slice(&e.planes.to_le_bytes());
        group.extend_from_slice(&e.bits.to_le_bytes());
        group.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes()); // nID = RT_ICON 资源 ID
    }

    // ---- 计算 .rsrc 段内各结构的偏移 ----
    let root_off = 0usize; // 16 + 2*8
    let icon_type_off = root_off + 32; // RT_ICON 目录：16 + n*8
    let group_type_off = icon_type_off + 16 + n * 8; // RT_GROUP_ICON 目录：16 + 8
    let mut lang_offs = Vec::with_capacity(n);
    let mut cur = group_type_off + 16 + 8;
    for _ in 0..n {
        lang_offs.push(cur); // 每个语言目录 16 + 8
        cur += 24;
    }
    let group_lang_off = cur;
    cur += 24;
    let data_entry_off = cur; // (n + 1) 个 IMAGE_RESOURCE_DATA_ENTRY，每个 16 字节
    cur += (n + 1) * 16;
    cur = (cur + 3) & !3;

    let mut blob_offs = Vec::with_capacity(n);
    let mut blob_cur = cur;
    for e in &icons {
        blob_offs.push(blob_cur);
        blob_cur += e.data.len();
        blob_cur = (blob_cur + 3) & !3;
    }
    let group_blob_off = blob_cur;
    blob_cur += group.len();
    blob_cur = (blob_cur + 3) & !3;
    let rsrc_size = blob_cur;

    let mut buf = vec![0u8; rsrc_size];

    // ---- 根目录：类型 3（RT_ICON）与类型 14（RT_GROUP_ICON） ----
    put_u16(&mut buf, root_off + 14, 2); // NumberOfIdEntries
    put_u32(&mut buf, root_off + 16, RT_ICON as u32);
    put_u32(&mut buf, root_off + 20, (icon_type_off as u32) | 0x8000_0000);
    put_u32(&mut buf, root_off + 24, RT_GROUP_ICON as u32);
    put_u32(&mut buf, root_off + 28, (group_type_off as u32) | 0x8000_0000);

    // ---- RT_ICON 目录：每个尺寸一个 ID（1..=n） ----
    put_u16(&mut buf, icon_type_off + 14, n as u16);
    for i in 0..n {
        let e = icon_type_off + 16 + i * 8;
        put_u32(&mut buf, e, (i + 1) as u32);
        put_u32(&mut buf, e + 4, (lang_offs[i] as u32) | 0x8000_0000);
    }

    // ---- RT_GROUP_ICON 目录：ID = 1（exe 默认图标取第一个图标组） ----
    put_u16(&mut buf, group_type_off + 14, 1);
    put_u32(&mut buf, group_type_off + 16, 1);
    put_u32(&mut buf, group_type_off + 20, (group_lang_off as u32) | 0x8000_0000);

    // ---- 语言目录 → 数据项 ----
    for i in 0..n {
        let off = lang_offs[i];
        put_u16(&mut buf, off + 14, 1);
        put_u32(&mut buf, off + 16, LANG_ZH_CN as u32);
        put_u32(&mut buf, off + 20, (data_entry_off + i * 16) as u32);
    }
    put_u16(&mut buf, group_lang_off + 14, 1);
    put_u32(&mut buf, group_lang_off + 16, LANG_ZH_CN as u32);
    put_u32(&mut buf, group_lang_off + 20, (data_entry_off + n * 16) as u32);

    // ---- 数据项（OffsetToData 是 RVA，需要重定位；先写段内相对偏移作为加数） ----
    let mut reloc_offs = Vec::with_capacity(n + 1);
    for i in 0..n {
        let off = data_entry_off + i * 16;
        put_u32(&mut buf, off, blob_offs[i] as u32);
        put_u32(&mut buf, off + 4, icons[i].data.len() as u32);
        put_u32(&mut buf, off + 8, 0); // CodePage
        put_u32(&mut buf, off + 12, 0); // Reserved
        reloc_offs.push(off as u32);
    }
    {
        let off = data_entry_off + n * 16;
        put_u32(&mut buf, off, group_blob_off as u32);
        put_u32(&mut buf, off + 4, group.len() as u32);
        reloc_offs.push(off as u32);
    }

    // ---- 写入数据块 ----
    for (i, e) in icons.iter().enumerate() {
        buf[blob_offs[i]..blob_offs[i] + e.data.len()].copy_from_slice(&e.data);
    }
    buf[group_blob_off..group_blob_off + group.len()].copy_from_slice(&group);

    // ---- 组装 COFF 对象文件 ----
    // 布局：20 字节文件头 + 40 字节节表 + .rsrc 原始数据 + 重定位表 + 符号表(1 项) + 字符串表
    let raw_ptr = 60usize;
    let raw_size = rsrc_size;
    let reloc_ptr = raw_ptr + raw_size;
    let nreloc = reloc_offs.len();
    let sym_ptr = reloc_ptr + nreloc * 10;
    let strtab_ptr = sym_ptr + 18;
    let total = strtab_ptr + 4;

    let mut obj = vec![0u8; total];
    // COFF 文件头
    put_u16(&mut obj, 0, 0x8664); // IMAGE_FILE_MACHINE_AMD64
    put_u16(&mut obj, 2, 1); // NumberOfSections
    put_u32(&mut obj, 4, 0); // TimeDateStamp
    put_u32(&mut obj, 8, sym_ptr as u32); // PointerToSymbolTable
    put_u32(&mut obj, 12, 1); // NumberOfSymbols
    put_u16(&mut obj, 16, 0); // SizeOfOptionalHeader
    put_u16(&mut obj, 18, 0); // Characteristics

    // 节表（.rsrc）
    let sh = 20;
    obj[sh..sh + 5].copy_from_slice(b".rsrc");
    put_u32(&mut obj, sh + 8, raw_size as u32); // VirtualSize
    put_u32(&mut obj, sh + 12, 0); // VirtualAddress
    put_u32(&mut obj, sh + 16, raw_size as u32); // SizeOfRawData
    put_u32(&mut obj, sh + 20, raw_ptr as u32); // PointerToRawData
    put_u32(&mut obj, sh + 24, reloc_ptr as u32); // PointerToRelocations
    put_u32(&mut obj, sh + 28, 0); // PointerToLinenumbers
    put_u16(&mut obj, sh + 32, nreloc as u16); // NumberOfRelocations
    put_u16(&mut obj, sh + 34, 0); // NumberOfLinenumbers
    put_u32(&mut obj, sh + 36, 0x4000_0040); // CNT_INITIALIZED_DATA | MEM_READ

    // 节数据
    obj[raw_ptr..raw_ptr + raw_size].copy_from_slice(&buf);

    // 重定位表：全部指向符号 0（.rsrc 节符号），类型 ADDR32NB
    for (i, &vaddr) in reloc_offs.iter().enumerate() {
        let off = reloc_ptr + i * 10;
        put_u32(&mut obj, off, vaddr);
        put_u32(&mut obj, off + 4, 0);
        put_u16(&mut obj, off + 8, REL_AMD64_ADDR32NB);
    }

    // 符号表：1 个节符号 ".rsrc"，Value=0，SectionNumber=1，StorageClass=STATIC
    obj[sym_ptr..sym_ptr + 8].copy_from_slice(b".rsrc\0\0\0");
    put_u32(&mut obj, sym_ptr + 8, 0);
    put_u16(&mut obj, sym_ptr + 12, 1);
    put_u16(&mut obj, sym_ptr + 14, 0);
    obj[sym_ptr + 16] = 3;
    obj[sym_ptr + 17] = 0;
    // 字符串表：仅 4 字节长度（0）
    put_u32(&mut obj, strtab_ptr, 4);

    obj
}

fn main() {
    println!("cargo:rerun-if-changed=assets/g304ctl.ico");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_path = manifest.join("assets").join("g304ctl.ico");
    let ico = fs::read(&ico_path).unwrap_or_else(|e| panic!("读取 {} 失败：{e}", ico_path.display()));
    let obj = build_resource_object(&ico);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj_path = out_dir.join("g304ctl_icon.o");
    fs::write(&obj_path, &obj).expect("写入资源对象失败");
    // 每个 cargo:rustc-link-arg 行会作为一个完整参数传给链接器（路径里的空格不会被拆分）
    println!("cargo:rustc-link-arg={}", obj_path.display());
}
