#![allow(
    clippy::unwrap_used,
    reason = "A large number of Inkwell functions return Results for error conditions we don't want to recover from"
)]

pub mod attrs;
mod funcs;

use inkwell::{
    AddressSpace, AtomicOrdering, AtomicRMWBinOp, FloatPredicate, IntPredicate,
    basic_block::BasicBlock,
    builder::Builder as LLVMBuilder,
    context::Context,
    llvm_sys::LLVMCallConv,
    module::{Linkage, Module},
    types::{
        BasicType, BasicTypeEnum, FloatType, IntMathType, IntType, PointerType, StructType,
        VoidType,
    },
    values::{
        BasicMetadataValueEnum, BasicValue, BasicValueEnum, FloatValue, FunctionValue,
        IntMathValue, IntValue, PointerValue,
    },
};

use irs::{
    Package,
    ty::{FieldId, Ty, TyContext, TyId},
};

use crate::abi::{Cast, FuncSig};

pub struct Builder<'ext, 'module, 'ctx> {
    ctx: &'ctx Context,
    pkg: &'ext Package,
    pub ty_ctx: &'ext TyContext,
    pub module: &'module Module<'ctx>,
    builder: LLVMBuilder<'ctx>,
}

impl<'ext, 'module, 'ctx> Builder<'ext, 'module, 'ctx> {
    pub fn new(
        pkg: &'ext Package,
        ty_ctx: &'ext TyContext,
        ctx: &'ctx Context,
        module: &'module Module<'ctx>,
    ) -> Self {
        Self {
            ctx,
            pkg,
            ty_ctx,
            module,
            builder: ctx.create_builder(),
        }
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn add_func(&self, name: &str, sig: &FuncSig, linkage: Linkage) -> FunctionValue<'ctx> {
        let func = self
            .module
            .add_function(name, sig.llvm_ty(self), Some(linkage));
        func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);
        // TODO: Want to be able to set this, but closure equality currently relies on comparing their function pointers.
        // func.as_global_value().set_unnamed_addr(true);
        sig.apply_attrs(self, &func);
        func
    }

    /* BLOCKS */

    pub fn add_block(&self, func: FunctionValue<'ctx>) -> BasicBlock<'ctx> {
        self.ctx.append_basic_block(func, "")
    }

    pub fn position_after(&self, block: BasicBlock<'ctx>) {
        self.builder.position_at_end(block);
    }

    /// # Panics
    /// Panics if the builder is not positioned.
    pub fn curr_block(&self) -> BasicBlock<'ctx> {
        self.builder.get_insert_block().unwrap()
    }

    /// # Panics
    /// Panics if the builder is not positioned, or is positioned but not within a function.
    pub fn curr_function(&self) -> FunctionValue<'ctx> {
        self.curr_block().get_parent().unwrap()
    }

    /* TYPES */

    pub fn ty_i64(&self) -> IntType<'ctx> {
        self.ctx.i64_type()
    }

    pub fn ty_i32(&self) -> IntType<'ctx> {
        self.ctx.i32_type()
    }

    pub fn ty_i16(&self) -> IntType<'ctx> {
        self.ctx.i16_type()
    }

    pub fn ty_i8(&self) -> IntType<'ctx> {
        self.ctx.i8_type()
    }

    pub fn ty_double(&self) -> FloatType<'ctx> {
        self.ctx.f64_type()
    }

    pub fn ty_bool(&self) -> IntType<'ctx> {
        self.ctx.bool_type()
    }

    pub fn ty_unit(&self) -> StructType<'ctx> {
        self.ty_struct(&[])
    }

    pub fn ty_closure(&self) -> BasicTypeEnum<'ctx> {
        self.ty_struct(&[
            // Drop, Copy, Environment. Null if no captures.
            self.ty_ptr().into(),
            // Function.
            self.ty_ptr().into(),
        ])
        .as_basic_type_enum()
    }

    pub fn ty_ptr(&self) -> PointerType<'ctx> {
        self.ctx.ptr_type(AddressSpace::default())
    }

    pub fn ty_b8(&self) -> ! {
        todo!("Byte type (blocked on https://github.com/TheDan64/inkwell/issues/748)")
    }

    pub fn ty_void(&self) -> VoidType<'ctx> {
        self.ctx.void_type()
    }

    pub fn ty_struct(&self, field_tys: &[BasicTypeEnum<'ctx>]) -> StructType<'ctx> {
        self.ctx.struct_type(field_tys, false)
    }

    /* CONSTANTS */

    pub fn const_i64(&self, value: i64) -> IntValue<'ctx> {
        self.ty_i64().const_int(value.cast_unsigned(), false)
    }

    pub fn const_u64(&self, value: u64) -> IntValue<'ctx> {
        self.ty_i64().const_int(value, false)
    }

    pub fn const_i8(&self, value: u8) -> IntValue<'ctx> {
        self.ty_i8().const_int(u64::from(value), false)
    }

    pub fn const_f64(&self, value: f64) -> FloatValue<'ctx> {
        self.ty_double().const_float(value)
    }

    pub fn const_bool(&self, value: bool) -> IntValue<'ctx> {
        match value {
            true => self.ty_bool().const_all_ones(),
            false => self.ty_bool().const_zero(),
        }
    }

    pub fn const_ptr_null(&self) -> PointerValue<'ctx> {
        self.ty_ptr().const_null()
    }

    pub fn const_ptr_dangling(&self, ty: TyId) -> PointerValue<'ctx> {
        let layout = self.ty_ctx.layout_of(ty);
        self.const_u64(layout.align.into())
            .const_to_pointer(self.ty_ptr())
    }

    /* TERMINATORS */

    /// Function return with value.
    pub fn ret<T: BasicValue<'ctx>>(&self, value: T) {
        self.builder.build_return(Some(&value)).unwrap();
    }

    /// Function return without value.
    pub fn ret_void(&self) {
        self.builder.build_return(None).unwrap();
    }

    /// Unconditional branch.
    pub fn br(&self, target: BasicBlock<'ctx>) {
        self.builder.build_unconditional_branch(target).unwrap();
    }

    /// Conditional branch.
    pub fn br_cond(
        &self,
        cond: IntValue<'ctx>,
        true_block: BasicBlock<'ctx>,
        false_block: BasicBlock<'ctx>,
    ) {
        self.builder
            .build_conditional_branch(cond, true_block, false_block)
            .unwrap();
    }

    /// TODO: Docs
    pub fn switch(
        &self,
        cond: IntValue<'ctx>,
        cases: &[(IntValue<'ctx>, BasicBlock<'ctx>)],
        default: BasicBlock<'ctx>,
    ) {
        self.builder.build_switch(cond, default, cases).unwrap();
    }

    /// Unreachable.
    ///
    /// # UB
    /// It is immediate UB if this instruction is ever executed.
    pub fn unreachable(&self) {
        self.builder.build_unreachable().unwrap();
    }

    /* UNARY OPERATIONS */

    pub fn not(&self, value: IntValue<'ctx>) -> IntValue<'ctx> {
        self.xor(value, value.get_type().const_all_ones())
    }

    pub fn neg_int(&self, value: IntValue<'ctx>) -> IntValue<'ctx> {
        self.sub_int(value.get_type().const_all_ones(), value)
    }

    pub fn neg_float(&self, value: FloatValue<'ctx>) -> FloatValue<'ctx> {
        self.builder.build_float_neg(value, "").unwrap()
    }

    /* ARITHMETIC OPERATIONS */

    // TODO: NSW/NUW flags

    pub fn add_int(&self, l: IntValue<'ctx>, r: IntValue<'ctx>) -> IntValue<'ctx> {
        self.builder.build_int_add(l, r, "").unwrap()
    }

    pub fn add_float(&self, l: FloatValue<'ctx>, r: FloatValue<'ctx>) -> FloatValue<'ctx> {
        self.builder.build_float_add(l, r, "").unwrap()
    }

    pub fn sub_int(&self, l: IntValue<'ctx>, r: IntValue<'ctx>) -> IntValue<'ctx> {
        self.builder.build_int_sub(l, r, "").unwrap()
    }

    pub fn sub_float(&self, l: FloatValue<'ctx>, r: FloatValue<'ctx>) -> FloatValue<'ctx> {
        self.builder.build_float_sub(l, r, "").unwrap()
    }

    pub fn mul_int(&self, l: IntValue<'ctx>, r: IntValue<'ctx>) -> IntValue<'ctx> {
        self.builder.build_int_mul(l, r, "").unwrap()
    }

    pub fn mul_float(&self, l: FloatValue<'ctx>, r: FloatValue<'ctx>) -> FloatValue<'ctx> {
        self.builder.build_float_mul(l, r, "").unwrap()
    }

    /// Integer quotient. TODO: Support exact flag?
    ///
    /// # UB
    /// It is immediate UB if `r` is zero. If `signed` is true, it is immediate UB is the result overflows.
    pub fn div_int(&self, l: IntValue<'ctx>, r: IntValue<'ctx>, signed: bool) -> IntValue<'ctx> {
        if signed {
            self.builder.build_int_signed_div(l, r, "").unwrap()
        } else {
            self.builder.build_int_unsigned_div(l, r, "").unwrap()
        }
    }

    pub fn div_float(&self, l: FloatValue<'ctx>, r: FloatValue<'ctx>) -> FloatValue<'ctx> {
        self.builder.build_float_div(l, r, "").unwrap()
    }

    // urem?
    // srem?
    // irem?

    pub fn numeric_op<
        const N: usize,
        FRes: BasicValue<'ctx>,
        IRes: BasicValue<'ctx>,
        FOp: FnOnce([FloatValue<'ctx>; N]) -> FRes,
        IOp: FnOnce([IntValue<'ctx>; N], bool) -> IRes,
    >(
        &self,
        ty: TyId,
        values: [BasicValueEnum<'ctx>; N],
        float_op: FOp,
        int_op: IOp,
    ) -> BasicValueEnum<'ctx> {
        if ty == self.ty_ctx.float() {
            float_op(values.map(|v| v.into_float_value())).as_basic_value_enum()
        } else {
            int_op(values.map(|v| v.into_int_value()), ty == self.ty_ctx.int())
                .as_basic_value_enum()
        }
    }

    /* BITWISE OPERATIONS */

    /// Left-shift.
    ///
    /// # Poison
    /// The result is poison if any of the following are true:
    /// - `rhs` is greater than or equal to the bit width of `lhs`
    /// - `nuw` is true and any non-zero bits are shifted out
    /// - `nsw` is true and any bits are shifted out that do not match the resulting sign bit
    pub fn shl(
        &self,
        lhs: IntValue<'ctx>,
        rhs: IntValue<'ctx>,
        nuw: bool,
        nsw: bool,
    ) -> IntValue<'ctx> {
        let result = self.builder.build_left_shift(lhs, rhs, "").unwrap();
        let instr = result.as_instruction().unwrap();
        instr.set_no_unsigned_wrap_flag(nuw).unwrap();
        instr.set_no_signed_wrap_flag(nsw).unwrap();
        result
    }

    /// Right-shift.
    ///
    /// # Poison
    /// The result is poison if any of the following are true:
    /// - `rhs` is greater than or equal to the bit width of `lhs`
    /// - `exact` is true and any non-zero bits are shifted out
    pub fn shr(
        &self,
        lhs: IntValue<'ctx>,
        rhs: IntValue<'ctx>,
        signed: bool,
        exact: bool,
    ) -> IntValue<'ctx> {
        let result = self
            .builder
            .build_right_shift(lhs, rhs, signed, "")
            .unwrap();
        result
            .as_instruction()
            .unwrap()
            .set_exact_flag(exact)
            .unwrap();
        result
    }

    /// Bitwise AND.
    pub fn and(&self, lhs: IntValue<'ctx>, rhs: IntValue<'ctx>) -> IntValue<'ctx> {
        self.builder.build_and(lhs, rhs, "").unwrap()
    }

    /// Bitwise OR.
    ///
    /// # Poison
    /// The result is poison if `disjoint` is true and both inputs have a one in the same bit position.
    pub fn or(&self, lhs: IntValue<'ctx>, rhs: IntValue<'ctx>, disjoint: bool) -> IntValue<'ctx> {
        let result = self.builder.build_or(lhs, rhs, "").unwrap();
        result
            .as_instruction()
            .unwrap()
            .set_disjoint_flag(disjoint)
            .unwrap();
        result
    }

    /// Bitwise XOR.
    pub fn xor(&self, lhs: IntValue<'ctx>, rhs: IntValue<'ctx>) -> IntValue<'ctx> {
        self.builder.build_xor(lhs, rhs, "").unwrap()
    }

    /* MEMORY ACCESS */

    /// Alloca.
    pub fn alloca(&self, size: u32, align: u32) -> PointerValue<'ctx> {
        let ty = self.ty_i8().array_type(size);
        // TODO: Use b8 instead of i8?
        let result = self.builder.build_alloca(ty, "").unwrap();
        result
            .as_instruction()
            .unwrap()
            .set_alignment(align)
            .unwrap();
        result
    }

    /// TODO: align?
    pub fn load<T: BasicType<'ctx>>(&self, ty: T, src: PointerValue<'ctx>) -> BasicValueEnum<'ctx> {
        self.builder.build_load(ty, src, "").unwrap()
    }

    /// TODO: align?
    pub fn store<V: BasicValue<'ctx>>(&self, dst: PointerValue<'ctx>, value: V) {
        self.builder.build_store(dst, value).unwrap();
    }

    // fence??
    // cmpxchg?

    pub fn atomicrmw(
        &self,
        operation: AtomicRMWBinOp,
        pointer: PointerValue<'ctx>,
        value: IntValue<'ctx>,
        ordering: AtomicOrdering,
    ) -> IntValue<'ctx> {
        self.builder
            .build_atomicrmw(operation, pointer, value, ordering)
            .unwrap()
    }

    /// Get element pointer, with the inbounds flag. `offset` is in bytes.
    ///
    /// # Poison
    /// The result is poison if any of the following are true:
    /// - the addition of the unsigned base address and the signed offset over/underflows 64 bits
    /// - the resulting pointer points outside of the [allocated object][https://llvm.org/docs/LangRef.html#allocatedobjects]
    ///   that the base pointer is [based on][https://llvm.org/docs/LangRef.html#pointeraliasing]
    pub fn gep(&self, base: PointerValue<'ctx>, offset: i64) -> PointerValue<'ctx> {
        let offset = self.const_i64(offset);
        // TODO: Use b8 instead of i8?
        unsafe {
            self.builder
                .build_in_bounds_gep(self.ty_i8(), base, &[offset], "")
                .unwrap()
        }
    }

    /* CONVERSIONS */

    /// Integer truncation.
    ///
    /// # IR Validity
    /// The bit width of `value` must be greater than the bit width of the `target` type.
    ///
    /// # Poison
    /// The result is poison if any of the following are true:
    /// - `nuw` is true and any of the truncated bits are non-zero
    /// - `nsw` is true and any of the truncated bits do not match the top bit of the result
    pub fn trunc(
        &self,
        value: IntValue<'ctx>,
        target: IntType<'ctx>,
        nuw: bool,
        nsw: bool,
    ) -> IntValue<'ctx> {
        let result = self.builder.build_int_truncate(value, target, "").unwrap();
        let instr = result.as_instruction().unwrap();
        instr.set_no_unsigned_wrap_flag(nuw).unwrap();
        instr.set_no_signed_wrap_flag(nsw).unwrap();
        result
    }

    /// Zero or sign extension.
    pub fn ext(
        &self,
        value: IntValue<'ctx>,
        target: IntType<'ctx>,
        signed: bool,
    ) -> IntValue<'ctx> {
        if signed {
            self.builder.build_int_s_extend(value, target, "").unwrap()
        } else {
            self.builder.build_int_z_extend(value, target, "").unwrap()
        }
    }

    /// Floating point to integer value conversion.
    ///
    /// # Semantics
    /// Rounds towards the nearest integer value, breaking ties towards zero.
    /// If `signed` is true, the resulting integer will be signed.
    ///
    /// # Poison
    /// The result is poison if `value` cannot fit into the `target` type.
    pub fn float_to_int(
        &self,
        value: FloatValue<'ctx>,
        target: IntType<'ctx>,
        signed: bool,
    ) -> IntValue<'ctx> {
        if signed {
            self.builder
                .build_float_to_signed_int(value, target, "")
                .unwrap()
        } else {
            self.builder
                .build_float_to_unsigned_int(value, target, "")
                .unwrap()
        }
    }

    /// Integer to floating point value conversion.
    ///
    /// # Semantics
    /// Converts to the corresponding floating point value.
    /// If the value cannot be exactly represented, the default rounding mode is used.
    /// If `signed` is true, the integer is interpreted as a signed value.
    ///
    /// # Poison
    /// The result is poison if `value` cannot fit into the `target` type.
    pub fn int_to_float(
        &self,
        value: IntValue<'ctx>,
        target: FloatType<'ctx>,
        signed: bool,
    ) -> FloatValue<'ctx> {
        if signed {
            self.builder
                .build_signed_int_to_float(value, target, "")
                .unwrap()
        } else {
            self.builder
                .build_unsigned_int_to_float(value, target, "")
                .unwrap()
        }
    }

    // fptrunc?
    // fpext?

    /// Pointer to integer conversion.
    ///
    /// # Semantics
    /// Produces a 64-bit integer. TODO: Allow different int sizes?
    /// Always captures the address and provenance of `value`. TODO: support for `ptrtoaddr`/not capturing provenance
    pub fn ptr_to_int(&self, value: PointerValue<'ctx>) -> IntValue<'ctx> {
        self.builder
            .build_ptr_to_int(value, self.ty_i64(), "")
            .unwrap()
    }

    /// Integer to pointer conversion.
    ///
    /// # Semantics
    /// Provenance??
    pub fn int_to_ptr(&self, value: IntValue<'ctx>) -> PointerValue<'ctx> {
        self.builder
            .build_int_to_ptr(value, self.ty_ptr(), "")
            .unwrap()
    }

    /// Bitwise type conversion.
    ///
    /// # IR Validity
    /// - The bit width of `value` must be equal to the bit width of the `target` type
    /// - If `value` is of a pointer type, `target` must be a pointer or byte type
    ///
    /// # Semantics
    /// This is a no-op conversion, as if `value` had been written to memory and read back as type `target`.
    ///
    /// If `value` is of the byte type:
    /// - If `target` is a byte type, the original bits are unchanged.
    /// - If `target` is a pointer type:
    ///   - If at least one bit of value is poison, the result is poison.
    ///   - If all bits of value are from the same pointer and are correctly ordered (there were no pointer bit swaps), the result is that pointer.
    ///   - Otherwise, the result is a pointer with the address given by the integer value of the input, and without provenance.
    /// - If `target` is an integer or floating-point type:
    ///   - If at least one bit of value is poison, the result is poison.
    ///   - Otherwise, the result is the value encoded by the input bits with their provenance stripped without being exposed.
    pub fn bitcast<V: BasicValue<'ctx>, T: BasicType<'ctx>>(
        &self,
        value: V,
        target: T,
    ) -> BasicValueEnum<'ctx> {
        self.builder.build_bit_cast(value, target, "").unwrap()
    }

    /* OTHER */

    pub fn cmp_int<T: IntMathValue<'ctx>>(
        &self,
        cond: IntPredicate,
        l: T,
        r: T,
    ) -> <T::BaseType as IntMathType<'ctx>>::ValueType {
        self.builder.build_int_compare(cond, l, r, "").unwrap()
    }

    pub fn cmp_float(
        &self,
        cond: FloatPredicate,
        l: FloatValue<'ctx>,
        r: FloatValue<'ctx>,
    ) -> IntValue<'ctx> {
        self.builder.build_float_compare(cond, l, r, "").unwrap()
    }

    /// Branch-free conditional selection.
    ///
    /// # IR Validity
    /// `cond` must be of type `i1`.
    pub fn select<T: BasicValue<'ctx>>(
        &self,
        cond: IntValue<'ctx>,
        true_val: T,
        false_val: T,
    ) -> BasicValueEnum<'ctx> {
        self.builder
            .build_select(cond, true_val, false_val, "")
            .unwrap()
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn call(
        &self,
        func: FunctionValue<'ctx>,
        sig: Option<&FuncSig>,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let call = self.builder.build_direct_call(func, args, "").unwrap();
        if let Some(sig) = sig {
            sig.apply_attrs(self, &call);
        }
        call.set_call_convention(LLVMCallConv::LLVMCCallConv as u32);
        call.try_as_basic_value().basic()
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn call_indirect(
        &self,
        ptr: PointerValue<'ctx>,
        sig: &FuncSig,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let ty = sig.llvm_ty(self);
        let call = self.builder.build_indirect_call(ty, ptr, args, "").unwrap();
        call.set_call_convention(LLVMCallConv::LLVMFastCallConv as u32);
        sig.apply_attrs(self, &call);
        call.try_as_basic_value().basic()
    }

    pub fn field(&self, ty: TyId, base: PointerValue<'ctx>, field: FieldId) -> PointerValue<'ctx> {
        let offset = self
            .ty_ctx
            .layout_of(ty)
            .fields
            .as_ref()
            .expect("Attempted to access a field of a type without fields")
            .offsets[field];
        self.gep(base, offset.into())
    }

    pub fn cast_to(
        &self,
        ty: TyId,
        cast: Cast,
        value: BasicValueEnum<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let scratch = self.alloca(cast.size(), cast.align());
        self.write(ty, scratch, value);
        self.load(cast.llvm_ty(self), scratch)
    }

    pub fn cast_from(
        &self,
        ty: TyId,
        cast: Cast,
        dst: PointerValue<'ctx>,
        value: BasicValueEnum<'ctx>,
    ) {
        let scratch = self.alloca(cast.size(), cast.align());
        self.store(scratch, value);
        let layout = self.ty_ctx.layout_of(ty);
        self.memcpy(dst, scratch, layout.size, layout.align);
    }

    pub fn read(&self, ty: TyId, place: PointerValue<'ctx>) -> BasicValueEnum<'ctx> {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt => self.load(self.ty_i64(), place),
            Ty::Byte => self.load(self.ty_i8(), place),
            Ty::Bool => self.load(self.ty_bool(), place),
            Ty::Float => self.load(self.ty_double(), place),
            Ty::Ptr => self.load(self.ty_ptr(), place),
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => place.as_basic_value_enum(),
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn write(&self, ty: TyId, dst: PointerValue<'ctx>, value: BasicValueEnum<'ctx>) {
        if self.ty_ctx.is_zst(ty) {
            // Avoid generating actual stores of ZSTs.
            return;
        }
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool | Ty::Ptr => {
                self.store(dst, value)
            }
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => {
                let layout = self.ty_ctx.layout_of(ty);
                self.memcpy(dst, value.into_pointer_value(), layout.size, layout.align)
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn copy(&self, ty: TyId, dst: PointerValue<'ctx>, src: PointerValue<'ctx>) {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Bool | Ty::Float | Ty::Ptr => {
                let value = self.read(ty, src);
                self.write(ty, dst, value);
            }
            Ty::Tuple(field_tys) => {
                let func = self.fields_copy(ty, field_tys.iter().map(|(f, ty)| (f, *ty)));
                let sig = Self::copy_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[dst.into(), src.into()]);
            }
            Ty::Func(_, _) => {
                // TODO: Rewrite
                let env = self.load(self.ty_ptr(), src);
                todo!("rewrite");

                // if env != null {
                //     let copy = *gep(env, 8);
                //     copy(dst, src);
                // } else {
                //     memcpy(...)
                // }

                // let copy_func = self
                //     .builder
                //     .build_struct_gep(self.ty_closure(), src, 3, "")
                //     .unwrap();
                // let copy_func = self
                //     .builder
                //     .build_load(self.ty_ptr(), copy_func, "")
                //     .unwrap();
                // self.builder
                //     .build_indirect_call(
                //         self.copy_func_ty(),
                //         copy_func.into_pointer_value(),
                //         &[dst.into(), src.into()],
                //         "",
                //     )
                //     .unwrap();
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_copy(ty, fields.iter().map(|(f, i)| (f, i.ty)));
                let sig = Self::copy_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[dst.into(), src.into()]);
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn drop(&self, ty: TyId, place: PointerValue<'ctx>) {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool | Ty::Ptr => {} // Trivial types.
            Ty::Tuple(field_tys) => {
                let func = self.fields_drop(ty, field_tys.iter().map(|(f, ty)| (f, *ty)));
                let sig = Self::drop_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[place.into()]);
            }
            Ty::Func(_, _) => {
                // TODO: Rewrite
                let env = self.load(self.ty_ptr(), place);
                todo!("rewrite");

                // if env != null {
                //     let drop = *env;
                //     drop(place);
                // }

                // let drop_func = self
                //     .builder
                //     .build_struct_gep(self.ty_closure(), place, 2, "")
                //     .unwrap();
                // let drop_func = self
                //     .builder
                //     .build_load(self.ty_ptr(), drop_func, "")
                //     .unwrap();
                // self.builder
                //     .build_indirect_call(
                //         self.drop_func_ty(),
                //         drop_func.into_pointer_value(),
                //         &[place.into()],
                //         "",
                //     )
                //     .unwrap();
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_drop(ty, fields.iter().map(|(f, i)| (f, i.ty)));
                let sig = Self::drop_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[place.into()]);
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn equals(
        &self,
        ty: TyId,
        lhs: BasicValueEnum<'ctx>,
        rhs: BasicValueEnum<'ctx>,
    ) -> IntValue<'ctx> {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Bool => {
                self.cmp_int(IntPredicate::EQ, lhs.into_int_value(), rhs.into_int_value())
            }
            Ty::Ptr => self.cmp_int(
                IntPredicate::EQ,
                lhs.into_pointer_value(),
                rhs.into_pointer_value(),
            ),
            Ty::Float => self.cmp_float(
                FloatPredicate::OEQ,
                lhs.into_float_value(),
                rhs.into_float_value(),
            ),
            Ty::Tuple(field_tys) => {
                let func = self.fields_equals(ty, field_tys.iter().map(|(f, ty)| (f, *ty)));
                let sig = Self::equals_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[lhs.into(), rhs.into()])
                    .unwrap()
                    .into_int_value()
            }
            Ty::Func(_, _) => {
                // Load the function pointers, which are stored second in the closures.
                let lhs_func = self.gep(lhs.into_pointer_value(), 8);
                let lhs_func = self.load(self.ty_ptr(), lhs_func).into_pointer_value();
                let rhs_func = self.gep(rhs.into_pointer_value(), 8);
                let rhs_func = self.load(self.ty_ptr(), rhs_func).into_pointer_value();

                // Test whether the function pointers are equal.
                self.cmp_int(IntPredicate::EQ, lhs_func, rhs_func)
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_equals(ty, fields.iter().map(|(f, i)| (f, i.ty)));
                let sig = Self::equals_func_sig(self.ty_ctx);
                self.call(func, Some(sig), &[lhs.into(), rhs.into()])
                    .unwrap()
                    .into_int_value()
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn global_string(&self, str: &str) -> PointerValue<'ctx> {
        self.builder
            .build_global_string_ptr(str, "")
            .unwrap()
            .as_pointer_value()
    }

    /* INTRINSIC CALLS */

    pub fn panic(&self, msg: &str) {
        let msg = self.global_string(msg);
        self.call(self.func_printf(), None, &[msg.into()]);
        self.call(self.func_abort(), None, &[]);
        self.unreachable();
    }

    // TODO: Alignment
    pub fn malloc(&self, ty: TyId) -> PointerValue<'ctx> {
        let layout = self.ty_ctx.layout_of(ty);
        if layout.is_zst() {
            self.const_ptr_dangling(ty)
        } else {
            let malloc = self.func_malloc();
            self.call(malloc, None, &[self.const_u64(layout.size.into()).into()])
                .unwrap()
                .into_pointer_value()
        }
    }

    pub fn memcpy(&self, dst: PointerValue<'ctx>, src: PointerValue<'ctx>, size: u32, align: u32) {
        let size = self.const_u64(size.into());
        self.builder
            .build_memcpy(dst, align, src, align, size)
            .unwrap();
    }
}
