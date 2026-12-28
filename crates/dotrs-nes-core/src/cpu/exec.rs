use crate::domain::{CpuAddr, StatusFlags};

use super::alu;
use super::opcode::{AddrMode, Mnemonic};
use super::{Cpu, CpuBus, ResolvedOperand};

impl Cpu {
    fn rmw_write<B: CpuBus>(
        bus: &mut B,
        eff: CpuAddr,
        old_val: u8,
        new_val: u8,
        pre_advanced: &mut u64,
    ) {
        bus.write(eff, old_val);
        bus.advance_cpu_cycles(1);
        *pre_advanced = pre_advanced.saturating_add(1);
        bus.write(eff, new_val);
    }

    pub(crate) fn execute_mnemonic<B: CpuBus>(
        &mut self,
        bus: &mut B,
        mnemonic: Mnemonic,
        mode: AddrMode,
        opnd: ResolvedOperand,
        extra_cycles: &mut u64,
        pre_advanced: &mut u64,
    ) {
        use Mnemonic::*;
        let eff = opnd.eff;
        match mnemonic {
            Adc => {
                let v = bus.read(eff);
                alu::adc(&mut self.regs, v);
            }
            And => {
                let v = bus.read(eff);
                alu::and(&mut self.regs, v);
            }
            Asl => {
                if mode == AddrMode::Acc {
                    let a = self.regs.a;
                    self.regs.a = alu::asl_val(&mut self.regs, a);
                } else {
                    let v = bus.read(eff);
                    let r = alu::asl_val(&mut self.regs, v);
                    Self::rmw_write(bus, eff, v, r, pre_advanced);
                }
            }
            Bcc => *extra_cycles = self.exec_branch(bus.read(eff), !self.regs.p.carry()),
            Bcs => *extra_cycles = self.exec_branch(bus.read(eff), self.regs.p.carry()),
            Beq => *extra_cycles = self.exec_branch(bus.read(eff), self.regs.p.zero()),
            Bit => {
                let v = bus.read(eff);
                alu::bit(&mut self.regs, v);
            }
            Bmi => *extra_cycles = self.exec_branch(bus.read(eff), self.regs.p.negative()),
            Bne => *extra_cycles = self.exec_branch(bus.read(eff), !self.regs.p.zero()),
            Bpl => *extra_cycles = self.exec_branch(bus.read(eff), !self.regs.p.negative()),
            Brk => {
                let return_pc = self.regs.pc.wrapping_add(1).raw();
                self.push_u16(bus, return_pc);
                self.push_byte(bus, self.regs.p.pushed_with_break());
                self.regs.p.set_interrupt_disable(true);
                self.regs.pc = bus.read_addr(CpuAddr::IRQ_VECTOR);
            }
            Bvc => *extra_cycles = self.exec_branch(bus.read(eff), !self.regs.p.overflow()),
            Bvs => *extra_cycles = self.exec_branch(bus.read(eff), self.regs.p.overflow()),
            Clc => self.regs.p.set_carry(false),
            Cld => self.regs.p.set_decimal(false),
            Cli => self.regs.p.set_interrupt_disable(false),
            Clv => self.regs.p.set_overflow(false),
            Cmp => {
                let v = bus.read(eff);
                let a = self.regs.a;
                alu::compare(&mut self.regs, a, v);
            }
            Cpx => {
                let v = bus.read(eff);
                let x = self.regs.x;
                alu::compare(&mut self.regs, x, v);
            }
            Cpy => {
                let v = bus.read(eff);
                let y = self.regs.y;
                alu::compare(&mut self.regs, y, v);
            }
            Dec => {
                let v = bus.read(eff);
                let r = alu::dec_val(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Dex => {
                self.regs.x = self.regs.x.wrapping_sub(1);
                self.regs.p.update_nz(self.regs.x);
            }
            Dey => {
                self.regs.y = self.regs.y.wrapping_sub(1);
                self.regs.p.update_nz(self.regs.y);
            }
            Eor => {
                let v = bus.read(eff);
                alu::eor(&mut self.regs, v);
            }
            Inc => {
                let v = bus.read(eff);
                let r = alu::inc_val(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Inx => {
                self.regs.x = self.regs.x.wrapping_add(1);
                self.regs.p.update_nz(self.regs.x);
            }
            Iny => {
                self.regs.y = self.regs.y.wrapping_add(1);
                self.regs.p.update_nz(self.regs.y);
            }
            Jmp => self.regs.pc = eff,
            Jsr => {
                let push_pc = self.regs.pc.wrapping_add(u16::MAX).raw();
                self.push_u16(bus, push_pc);
                self.regs.pc = eff;
            }
            Lda => {
                let v = bus.read(eff);
                self.regs.a = v;
                self.regs.p.update_nz(v);
            }
            Ldx => {
                let v = bus.read(eff);
                self.regs.x = v;
                self.regs.p.update_nz(v);
            }
            Ldy => {
                let v = bus.read(eff);
                self.regs.y = v;
                self.regs.p.update_nz(v);
            }
            Lsr => {
                if mode == AddrMode::Acc {
                    let a = self.regs.a;
                    self.regs.a = alu::lsr_val(&mut self.regs, a);
                } else {
                    let v = bus.read(eff);
                    let r = alu::lsr_val(&mut self.regs, v);
                    Self::rmw_write(bus, eff, v, r, pre_advanced);
                }
            }
            Nop => {
                if mode != AddrMode::Imp {
                    let _ = bus.read(eff);
                }
            }
            Ora => {
                let v = bus.read(eff);
                alu::ora(&mut self.regs, v);
            }
            Pha => self.push_byte(bus, self.regs.a),
            Php => self.push_byte(bus, self.regs.p.pushed_with_break()),
            Pla => {
                let v = self.pop_byte(bus);
                self.regs.a = v;
                self.regs.p.update_nz(v);
            }
            Plp => {
                let pulled = self.pop_byte(bus);
                self.regs.p = StatusFlags::from_pulled(pulled);
            }
            Rol => {
                if mode == AddrMode::Acc {
                    let a = self.regs.a;
                    self.regs.a = alu::rol_val(&mut self.regs, a);
                } else {
                    let v = bus.read(eff);
                    let r = alu::rol_val(&mut self.regs, v);
                    Self::rmw_write(bus, eff, v, r, pre_advanced);
                }
            }
            Ror => {
                if mode == AddrMode::Acc {
                    let a = self.regs.a;
                    self.regs.a = alu::ror_val(&mut self.regs, a);
                } else {
                    let v = bus.read(eff);
                    let r = alu::ror_val(&mut self.regs, v);
                    Self::rmw_write(bus, eff, v, r, pre_advanced);
                }
            }
            Rti => {
                let pulled = self.pop_byte(bus);
                self.regs.p = StatusFlags::from_pulled(pulled);
                self.regs.pc = CpuAddr::new(self.pop_u16(bus));
            }
            Rts => {
                let ret = self.pop_u16(bus);
                self.regs.pc = CpuAddr::new(ret.wrapping_add(1));
            }
            Sbc => {
                let v = bus.read(eff);
                alu::sbc(&mut self.regs, v);
            }
            Sec => self.regs.p.set_carry(true),
            Sed => self.regs.p.set_decimal(true),
            Sei => self.regs.p.set_interrupt_disable(true),
            Sta => bus.write(eff, self.regs.a),
            Stx => bus.write(eff, self.regs.x),
            Sty => bus.write(eff, self.regs.y),
            Tax => {
                self.regs.x = self.regs.a;
                self.regs.p.update_nz(self.regs.x);
            }
            Tay => {
                self.regs.y = self.regs.a;
                self.regs.p.update_nz(self.regs.y);
            }
            Tsx => {
                self.regs.x = self.regs.sp;
                self.regs.p.update_nz(self.regs.x);
            }
            Txa => {
                self.regs.a = self.regs.x;
                self.regs.p.update_nz(self.regs.a);
            }
            Txs => self.regs.sp = self.regs.x,
            Tya => {
                self.regs.a = self.regs.y;
                self.regs.p.update_nz(self.regs.a);
            }
            Alr => {
                let v = bus.read(eff);
                alu::alr(&mut self.regs, v);
            }
            Anc => {
                let v = bus.read(eff);
                alu::anc(&mut self.regs, v);
            }
            Arr => {
                let v = bus.read(eff);
                alu::arr(&mut self.regs, v);
            }
            Axs => {
                let v = bus.read(eff);
                alu::axs(&mut self.regs, v);
            }
            Dcp => {
                let v = bus.read(eff);
                let r = alu::dcp(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Isb => {
                let v = bus.read(eff);
                let r = alu::isb(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Jam => {}
            Las => {
                let v = bus.read(eff);
                alu::las(&mut self.regs, v);
            }
            Lax => {
                let v = bus.read(eff);
                alu::lax(&mut self.regs, v);
            }
            Rla => {
                let v = bus.read(eff);
                let r = alu::rla(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Rra => {
                let v = bus.read(eff);
                let r = alu::rra(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Sax => bus.write(eff, self.regs.a & self.regs.x),
            Sha => {
                let (dst, val) =
                    alu::compute_masked_store(opnd.base, eff, self.regs.a & self.regs.x);
                bus.write(dst, val);
            }
            Shx => {
                let (dst, val) = alu::compute_masked_store(opnd.base, eff, self.regs.x);
                bus.write(dst, val);
            }
            Shy => {
                let (dst, val) = alu::compute_masked_store(opnd.base, eff, self.regs.y);
                bus.write(dst, val);
            }
            Slo => {
                let v = bus.read(eff);
                let r = alu::slo(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Sre => {
                let v = bus.read(eff);
                let r = alu::sre(&mut self.regs, v);
                Self::rmw_write(bus, eff, v, r, pre_advanced);
            }
            Tas => {
                self.regs.sp = self.regs.a & self.regs.x;
                let (dst, val) = alu::compute_masked_store(opnd.base, eff, self.regs.sp);
                bus.write(dst, val);
            }
            Xaa => {
                let v = bus.read(eff);
                alu::xaa(&mut self.regs, v);
            }
        }
    }
}
