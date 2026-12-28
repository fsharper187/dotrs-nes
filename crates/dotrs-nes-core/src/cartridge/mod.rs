pub use builtin_roms::{
    SOLID_TILE_1, build_apu_5ch_rom, build_battery_sram_rom, build_builtin_apu_showcase_rom,
    build_builtin_demo_rom, build_cpu_precision_rom, build_joypad_echo_rom, build_mmc3_irq_rom,
    build_sprite0_split_rom,
};
pub use mapper_mmc1::Mmc1Mapper;
pub use mapper_mmc3::{Mmc3Mapper, Mmc3Spec};
pub use mapper_nrom::NromMapper;
pub use mapper_simple::{CnromMapper, UxromMapper};
pub use rom_builder::{Asm6502, InesRomBuilder};

mod builtin_roms;
mod mapper_mmc1;
mod mapper_mmc3;
mod mapper_nrom;
mod mapper_simple;
mod rom_builder;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::IO::Hashing::Crc32;
use dotrs::System::IO::SliceCursor;

use crate::domain::{
    CpuAddr, InesFormatVariant, MapperId, Mirroring, NesError, NesResult, PpuAddr, RomQuota,
};
use crate::memory::{RomBank, StateReader, StateWriter};

/// 解析済み iNES v1 / NES 2.0 カートリッジヘッダです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InesHeader {
    pub format: InesFormatVariant,
    pub mapper_id: MapperId,
    pub submapper: u8,
    pub mirroring: Mirroring,
    pub has_battery: bool,
    pub has_trainer: bool,
    pub prg_rom_bytes: usize,
    pub chr_rom_bytes: usize,
    pub chr_ram_bytes: usize,
}

impl InesHeader {
    pub fn parse(bytes: &[u8]) -> NesResult<Self> {
        let parsed = ParsedInesImage::parse(bytes)?;
        Ok(parsed.header)
    }
}

/// ヘッダとペイロード領域（Trainer / PRG-ROM / CHR-ROM）を分離した解析結果です。
pub struct ParsedInesImage<'a> {
    pub header: InesHeader,
    pub trainer: Option<&'a [u8]>,
    pub prg_rom: &'a [u8],
    pub chr_rom: &'a [u8],
}

impl<'a> ParsedInesImage<'a> {
    /// `SliceCursor` のみを用いて iNES v1 / NES 2.0 バイナリ全体を境界安全に検証・分解します。
    pub fn parse(bytes: &'a [u8]) -> NesResult<Self> {
        if bytes.len() > RomQuota::MAX_TOTAL_FILE_BYTES {
            return Err(NesError::QuotaExceeded);
        }
        if bytes.len() < RomQuota::HEADER_BYTES {
            return Err(NesError::TruncatedRom);
        }

        let mut cursor = SliceCursor::new(bytes);
        let magic = cursor
            .read_exact_slice(RomQuota::MAGIC_BYTES)
            .map_err(|_| NesError::TruncatedRom)?;
        if magic != RomQuota::INES_MAGIC.as_slice() {
            return Err(NesError::InvalidHeaderMagic);
        }

        let prg_lsb = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let chr_lsb = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let flag6 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let flag7 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let byte8 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let byte9 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let _byte10 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let _byte11 = cursor.read_u8().map_err(|_| NesError::TruncatedRom)?;
        let tail = cursor
            .read_exact_slice(RomQuota::TAIL_ZERO_BYTES)
            .map_err(|_| NesError::TruncatedRom)?;

        let format = if (flag7 & RomQuota::FLAG7_NES2_MASK) == RomQuota::FLAG7_NES2_SIGNATURE {
            InesFormatVariant::Nes20
        } else {
            InesFormatVariant::InesV1
        };

        let mirroring = if (flag6 & RomQuota::FLAG6_FOUR_SCREEN_MASK) != 0 {
            Mirroring::FourScreen
        } else if (flag6 & RomQuota::FLAG6_VERTICAL_MASK) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };

        let has_battery = (flag6 & RomQuota::FLAG6_BATTERY_MASK) != 0;
        let has_trainer = (flag6 & RomQuota::FLAG6_TRAINER_MASK) != 0;

        let (mapper_raw, submapper) = match format {
            InesFormatVariant::Nes20 => {
                let lo = (flag6 >> RomQuota::FLAG6_MAPPER_LOW_SHIFT) as u16;
                let hi = (flag7 & RomQuota::FLAG7_MAPPER_HIGH_MASK) as u16;
                let ext = ((byte8 & RomQuota::BYTE8_MAPPER_EXT_MASK) as u16)
                    << RomQuota::BYTE8_MAPPER_EXT_SHIFT;
                let sub = (byte8 >> RomQuota::NES2_SUBMAPPER_SHIFT) & RomQuota::NES2_SUBMAPPER_MASK;
                (lo | hi | ext, sub)
            }
            InesFormatVariant::InesV1 => {
                let lo = (flag6 >> RomQuota::FLAG6_MAPPER_LOW_SHIFT) as u16;
                let tail_all_zero = tail.iter().all(|&b| b == 0);
                let reserved_clear = (flag7 & RomQuota::FLAG7_NES2_MASK) == 0;
                let id = if reserved_clear && tail_all_zero {
                    lo | ((flag7 & RomQuota::FLAG7_MAPPER_HIGH_MASK) as u16)
                } else {
                    lo
                };
                (id, 0)
            }
        };

        let (prg_banks, chr_banks) = match format {
            InesFormatVariant::Nes20 => {
                let prg_msb = (byte9 as u16) & RomQuota::BYTE9_PRG_MSB_MASK;
                let chr_msb = ((byte9 as u16) >> RomQuota::BYTE9_CHR_MSB_SHIFT)
                    & RomQuota::BYTE9_CHR_MSB_MASK;
                let prg = (prg_lsb as u16) | (prg_msb << RomQuota::BANK_MSB_SHIFT);
                let chr = (chr_lsb as u16) | (chr_msb << RomQuota::BANK_MSB_SHIFT);
                (prg as usize, chr as usize)
            }
            InesFormatVariant::InesV1 => (prg_lsb as usize, chr_lsb as usize),
        };

        if prg_banks == 0 {
            return Err(NesError::InvalidArgument(String::from(
                "PRG-ROM バンク数が 0 です",
            )));
        }

        let prg_rom_bytes = prg_banks
            .checked_mul(RomQuota::PRG_ROM_UNIT_BYTES)
            .ok_or(NesError::QuotaExceeded)?;
        if prg_rom_bytes > RomQuota::MAX_PRG_ROM_BYTES {
            return Err(NesError::QuotaExceeded);
        }

        let chr_rom_bytes = chr_banks
            .checked_mul(RomQuota::CHR_ROM_UNIT_BYTES)
            .ok_or(NesError::QuotaExceeded)?;
        if chr_rom_bytes > RomQuota::MAX_CHR_ROM_BYTES {
            return Err(NesError::QuotaExceeded);
        }

        let chr_ram_bytes = if chr_rom_bytes == 0 {
            RomQuota::DEFAULT_CHR_RAM_BYTES
        } else {
            0
        };

        let trainer = if has_trainer {
            Some(
                cursor
                    .read_exact_slice(RomQuota::TRAINER_BYTES)
                    .map_err(|_| NesError::TruncatedRom)?,
            )
        } else {
            None
        };

        let prg_rom = cursor
            .read_exact_slice(prg_rom_bytes)
            .map_err(|_| NesError::TruncatedRom)?;
        let chr_rom = if chr_rom_bytes > 0 {
            cursor
                .read_exact_slice(chr_rom_bytes)
                .map_err(|_| NesError::TruncatedRom)?
        } else {
            &[]
        };

        let header = InesHeader {
            format,
            mapper_id: MapperId::new(mapper_raw),
            submapper,
            mirroring,
            has_battery,
            has_trainer,
            prg_rom_bytes,
            chr_rom_bytes,
            chr_ram_bytes,
        };

        Ok(Self {
            header,
            trainer,
            prg_rom,
            chr_rom,
        })
    }
}

/// 添字ゼロ・ゼロ除算フリーのバンクオフセット解決ヘルパーです。
pub fn resolve_bank_offset(
    bank: usize,
    bank_count: usize,
    unit_bytes: usize,
    in_bank_offset: usize,
) -> usize {
    let wrapped = bank.checked_rem(bank_count).unwrap_or(0);
    wrapped
        .saturating_mul(unit_bytes)
        .saturating_add(in_bank_offset)
}

/// 全 5 マッパー共通のカートリッジインターフェースです。
pub trait Mapper {
    fn mapper_id(&self) -> MapperId;
    fn mirroring(&self) -> Mirroring;
    fn cpu_peek(&self, addr: CpuAddr) -> Option<u8>;
    fn cpu_read(&mut self, addr: CpuAddr) -> Option<u8>;
    fn cpu_write(&mut self, addr: CpuAddr, val: u8) -> bool;
    fn ppu_peek(&self, addr: PpuAddr) -> u8;
    fn ppu_read(&mut self, addr: PpuAddr) -> u8;
    fn ppu_write(&mut self, addr: PpuAddr, val: u8);
    fn notify_ppu_address(&mut self, _addr: PpuAddr, _ppu_dot: u64) {}
    fn tick_cpu_cycle(&mut self) {}
    fn irq_pending(&self) -> bool {
        false
    }
    fn sram_slice(&self) -> &[u8];
    fn load_sram(&mut self, data: &[u8]);
    fn save_state(&self, writer: &mut StateWriter);
    fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()>;
}

/// 読み込み済みカートリッジ本体です。
pub struct Cartridge {
    header: InesHeader,
    prg_crc32: u32,
    chr_crc32: u32,
    chr_len: u32,
    trainer: Option<Vec<u8>>,
    mapper: Box<dyn Mapper>,
}

impl Cartridge {
    /// iNES v1 / NES 2.0 バイト列から対応 5 マッパー（0..=4）のいずれかを構築します。
    pub fn from_ines_bytes(bytes: &[u8]) -> NesResult<Self> {
        let parsed = ParsedInesImage::parse(bytes)?;
        let header = parsed.header;
        let prg_bank = RomBank::from_slice(parsed.prg_rom);
        let prg_crc32 = prg_bank.crc32();
        let chr_crc32 = Crc32::hash_to_u32(parsed.chr_rom);
        let chr_len = parsed.chr_rom.len() as u32;
        let mapper: Box<dyn Mapper> = match header.mapper_id {
            MapperId::NROM => Box::new(NromMapper::create(
                header.mirroring,
                prg_bank,
                parsed.chr_rom,
            )?),
            MapperId::MMC1 => Box::new(Mmc1Mapper::create(
                header.mirroring,
                prg_bank,
                parsed.chr_rom,
            )),
            MapperId::UXROM => Box::new(UxromMapper::create(
                header.mirroring,
                header.submapper,
                prg_bank,
                parsed.chr_rom,
            )),
            MapperId::CNROM => Box::new(CnromMapper::create(
                header.mirroring,
                header.submapper,
                prg_bank,
                parsed.chr_rom,
            )),
            MapperId::MMC3 => Box::new(Mmc3Mapper::create(
                header.mirroring,
                prg_bank,
                parsed.chr_rom,
            )),
            other => return Err(NesError::UnsupportedMapper(other.raw())),
        };
        let trainer = parsed.trainer.map(|slice| slice.to_vec());
        Ok(Self {
            header,
            prg_crc32,
            chr_crc32,
            chr_len,
            trainer,
            mapper,
        })
    }

    pub fn header(&self) -> &InesHeader {
        &self.header
    }

    pub const fn prg_crc32(&self) -> u32 {
        self.prg_crc32
    }

    pub const fn chr_crc32(&self) -> u32 {
        self.chr_crc32
    }

    pub const fn chr_len(&self) -> u32 {
        self.chr_len
    }

    pub fn trainer(&self) -> Option<&[u8]> {
        self.trainer.as_deref()
    }

    pub fn mapper_id(&self) -> MapperId {
        self.mapper.mapper_id()
    }

    pub fn mirroring(&self) -> Mirroring {
        self.mapper.mirroring()
    }

    pub fn cpu_peek(&self, addr: CpuAddr) -> Option<u8> {
        self.mapper.cpu_peek(addr)
    }

    pub fn cpu_read(&mut self, addr: CpuAddr) -> Option<u8> {
        self.mapper.cpu_read(addr)
    }

    pub fn cpu_write(&mut self, addr: CpuAddr, val: u8) -> bool {
        self.mapper.cpu_write(addr, val)
    }

    pub fn ppu_peek(&self, addr: PpuAddr) -> u8 {
        self.mapper.ppu_peek(addr)
    }

    pub fn ppu_read(&mut self, addr: PpuAddr) -> u8 {
        self.mapper.ppu_read(addr)
    }

    pub fn ppu_write(&mut self, addr: PpuAddr, val: u8) {
        self.mapper.ppu_write(addr, val);
    }

    pub fn notify_ppu_address(&mut self, addr: PpuAddr, ppu_dot: u64) {
        self.mapper.notify_ppu_address(addr, ppu_dot);
    }

    pub fn tick_cpu_cycle(&mut self) {
        self.mapper.tick_cpu_cycle();
    }

    pub fn irq_pending(&self) -> bool {
        self.mapper.irq_pending()
    }

    pub fn sram_slice(&self) -> &[u8] {
        self.mapper.sram_slice()
    }

    pub fn load_sram(&mut self, data: &[u8]) {
        self.mapper.load_sram(data);
    }

    pub fn save_state(&self, writer: &mut StateWriter) {
        self.mapper.save_state(writer);
    }

    pub fn load_state(&mut self, reader: &mut StateReader<'_>) -> NesResult<()> {
        self.mapper.load_state(reader)
    }
}
