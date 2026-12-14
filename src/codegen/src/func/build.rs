use inkwell::{
    AddressSpace, FloatPredicate, IntPredicate,
    basic_block::BasicBlock,
    builder::{Builder, BuilderError},
    context::Context,
    llvm_sys::LLVMCallConv,
    module::{Linkage, Module},
    passes::PassBuilderOptions,
    targets::{
        FileType, InitializationConfig, Target as LLVMTarget, TargetMachine, TargetMachineOptions,
    },
    types::{BasicType, BasicTypeEnum, FloatType, FunctionType, IntType, PointerType, VoidType},
    values::{
        BasicMetadataValueEnum, BasicValue, BasicValueEnum, FloatValue, FunctionValue, IntValue,
        PointerValue,
    },
};
use irs::{
    mir::{Func, LocalId},
    ty::{FieldId, Ty, TyId},
};

use crate::{abi::FuncSig, func::FuncContext};

impl<'ctx> FuncContext<'_, '_, 'ctx> {
    pub fn const_i64_signed(&self, value: i64) -> IntValue<'ctx> {
        self.ty_i64().const_int(value.cast_unsigned(), false)
    }

    pub fn const_i64_unsigned(&self, value: u64) -> IntValue<'ctx> {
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
        let layout = self.state.ty_ctx.layout_of(ty);
        self.const_i64_unsigned(layout.align.into())
            .const_to_pointer(self.ty_ptr())
    }

    pub fn build_numeric_op<
        const N: usize,
        FRes: BasicValue<'ctx>,
        IRes: BasicValue<'ctx>,
        FOp: FnOnce([FloatValue<'ctx>; N]) -> Result<FRes, BuilderError>,
        IOp: FnOnce([IntValue<'ctx>; N], bool) -> Result<IRes, BuilderError>,
    >(
        &self,
        ty: TyId,
        values: [BasicValueEnum<'ctx>; N],
        float_op: FOp,
        int_op: IOp,
    ) -> BasicValueEnum<'ctx> {
        if ty == self.state.ty_ctx.float() {
            float_op(values.map(|v| v.into_float_value()))
                .unwrap()
                .as_basic_value_enum()
        } else {
            int_op(
                values.map(|v| v.into_int_value()),
                ty == self.state.ty_ctx.int(),
            )
            .unwrap()
            .as_basic_value_enum()
        }
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn build_call(
        &self,
        func: FunctionValue<'ctx>,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let call = self
            .state
            .builder
            .build_direct_call(func, args, "")
            .unwrap();
        // TODO: attrs
        call.set_call_convention(LLVMCallConv::LLVMCCallConv as u32);
        call.try_as_basic_value().basic()
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn build_indirect_call(
        &self,
        sig: FuncSig,
        ptr: PointerValue<'ctx>,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let ty = sig.llvm_ty(self.state);
        let call = self
            .state
            .builder
            .build_indirect_call(ty, ptr, args, "")
            .unwrap();
        call.set_call_convention(LLVMCallConv::LLVMFastCallConv as u32);
        sig.apply_attrs(self.state, &call);
        call.try_as_basic_value().basic()
    }

    pub fn build_local_alloca(&mut self, local: LocalId) -> PointerValue<'ctx> {
        let local = self.mir_func.local(local);

        let name = match local.ident {
            Some(ident) => &ident.str(),
            None => "",
        };

        let curr_block = self.curr_block();
        let head_block = self.curr_function().get_first_basic_block().unwrap();

        if let Some(first_instr) = head_block.get_first_instruction() {
            self.state.builder.position_before(&first_instr);
        } else {
            self.state.builder.position_at_end(head_block);
        }

        let layout = self.state.ty_ctx.layout_of(local.ty);
        // TODO: Use b8 instead of i8?
        let alloc = self
            .state
            .builder
            .build_alloca(self.ty_i8().array_type(layout.size), name)
            .unwrap();
        alloc
            .as_instruction_value()
            .unwrap()
            .set_alignment(layout.align)
            .unwrap();

        self.state.builder.position_at_end(curr_block);

        alloc
    }

    pub fn build_gep(&self, base: PointerValue<'ctx>, offset: u32) -> PointerValue<'ctx> {
        let offset = self.const_i64_unsigned(offset.into());
        // TODO: Use b8 instead of i8?
        unsafe {
            self.state
                .builder
                .build_in_bounds_gep(self.ty_i8(), base, &[offset], "")
                .unwrap()
        }
    }

    pub fn build_field(
        &self,
        ty: TyId,
        base: PointerValue<'ctx>,
        field: FieldId,
    ) -> PointerValue<'ctx> {
        let offset = self
            .state
            .ty_ctx
            .layout_of(ty)
            .fields
            .as_ref()
            .expect("Attempted to access a field of a type without fields")
            .offsets[field];
        self.build_gep(base, offset)
    }

    pub fn build_read(&mut self, ty: TyId, place: PointerValue<'ctx>) -> BasicValueEnum<'ctx> {
        match self.state.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt => self
                .state
                .builder
                .build_load(self.ty_i64(), place, "")
                .unwrap(),
            Ty::Byte => self
                .state
                .builder
                .build_load(self.ty_i8(), place, "")
                .unwrap(),
            Ty::Bool => self
                .state
                .builder
                .build_load(self.ty_bool(), place, "")
                .unwrap(),
            Ty::Float => self
                .state
                .builder
                .build_load(self.ty_double(), place, "")
                .unwrap(),
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => place.as_basic_value_enum(),
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn build_store(&self, ty: TyId, dst: PointerValue<'ctx>, value: BasicValueEnum<'ctx>) {
        if self.state.ty_ctx.is_zst(ty) {
            // Avoid generating actual stores of ZSTs.
            return;
        }
        match self.state.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => {
                self.state.builder.build_store(dst, value).unwrap();
            }
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => {
                self.build_memcpy(ty, dst, value.into_pointer_value())
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn build_copy(&mut self, ty: TyId, src: PointerValue<'ctx>, dst: PointerValue<'ctx>) {
        match self.state.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Bool | Ty::Float => {
                let value = self.build_read(ty, src);
                self.build_store(ty, dst, value);
            }
            Ty::Tuple(field_tys) => {
                let func = self.fields_copy(ty, field_tys);
                self.build_call(func, &[dst.into(), src.into()]);
            }
            Ty::Func(_, _) => {
                let copy_func = self
                    .builder
                    .build_struct_gep(self.ty_closure(), src, 3, "")
                    .unwrap();
                let copy_func = self
                    .builder
                    .build_load(self.ty_ptr(), copy_func, "")
                    .unwrap();
                self.builder
                    .build_indirect_call(
                        self.copy_func_ty(),
                        copy_func.into_pointer_value(),
                        &[dst.into(), src.into()],
                        "",
                    )
                    .unwrap();
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_copy(ty, fields.iter());
                self.build_call(func, &[dst.into(), src.into()]);
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn build_drop(&mut self, ty: TyId, place: PointerValue<'ctx>) {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => {} // Trivial types.
            Ty::Tuple(field_tys) => {
                let func = self.fields_drop(ty, field_tys);
                self.build_call(func, &[place.into()]);
            }
            Ty::Func(_, _) => {
                let drop_func = self
                    .builder
                    .build_struct_gep(self.ty_closure(), place, 2, "")
                    .unwrap();
                let drop_func = self
                    .builder
                    .build_load(self.ty_ptr(), drop_func, "")
                    .unwrap();
                self.builder
                    .build_indirect_call(
                        self.drop_func_ty(),
                        drop_func.into_pointer_value(),
                        &[place.into()],
                        "",
                    )
                    .unwrap();
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_drop(ty, fields.values());
                self.build_call(func, &[place.into()]);
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn build_equals(
        &mut self,
        ty: TyId,
        lhs: BasicValueEnum<'ctx>,
        rhs: BasicValueEnum<'ctx>,
    ) -> IntValue<'ctx> {
        match self.ty_ctx.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Bool => self
                .builder
                .build_int_compare(
                    IntPredicate::EQ,
                    lhs.into_int_value(),
                    rhs.into_int_value(),
                    "",
                )
                .unwrap(),
            Ty::Float => self
                .builder
                .build_float_compare(
                    FloatPredicate::OEQ,
                    lhs.into_float_value(),
                    rhs.into_float_value(),
                    "",
                )
                .unwrap(),
            Ty::Tuple(field_tys) => {
                let func = self.fields_equals(ty, field_tys);
                self.build_call(func, &[lhs.into(), rhs.into()])
                    .unwrap()
                    .into_int_value()
            }
            Ty::Func(_, _) => {
                // Load the function pointers, which are stored first in the closures.
                let lhs_func = self
                    .builder
                    .build_load(self.ty_ptr(), lhs.into_pointer_value(), "")
                    .unwrap()
                    .into_pointer_value();
                let rhs_func = self
                    .builder
                    .build_load(self.ty_ptr(), rhs.into_pointer_value(), "")
                    .unwrap()
                    .into_pointer_value();

                // Test whether the function pointers are equal.
                self.builder
                    .build_int_compare(IntPredicate::EQ, lhs_func, rhs_func, "")
                    .unwrap()
            }
            Ty::Named { fields, .. } => {
                let func = self.fields_equals(ty, fields.values());
                self.build_call(func, &[lhs.into(), rhs.into()])
                    .unwrap()
                    .into_int_value()
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    pub fn build_panic(&mut self, msg: &str) {
        let msg = self
            .builder
            .build_global_string_ptr(msg, "")
            .unwrap()
            .as_pointer_value();
        let panic = self.panic();
        self.build_call(panic, &[msg.into()]);
        self.builder.build_unreachable().unwrap();
    }

    pub fn build_malloc(&mut self, ty: TyId) -> PointerValue<'ctx> {
        let layout = self.ty_ctx.layout_of(ty);
        if layout.is_zst() {
            self.const_ptr_dangling(ty)
        } else {
            let malloc = self.malloc();
            self.build_call(
                malloc,
                &[self.const_i64_unsigned(layout.size.into()).into()],
            )
            .unwrap()
            .into_pointer_value()
        }
    }

    pub fn build_memcpy(&self, ty: TyId, dst: PointerValue<'ctx>, src: PointerValue<'ctx>) {
        let layout = self.ty_ctx.layout_of(ty);
        let size = self.const_i64_unsigned(layout.size.into());
        self.builder
            .build_memcpy(dst, layout.align, src, layout.align, size)
            .unwrap();
    }

    /// # Panics
    /// Panics if the builder is not positioned.
    pub fn curr_block(&self) -> BasicBlock<'ctx> {
        self.state.builder.get_insert_block().unwrap()
    }

    /// # Panics
    /// Panics if the builder is not positioned, or is positioned but not within a function.
    pub fn curr_function(&self) -> FunctionValue<'ctx> {
        self.curr_block().get_parent().unwrap()
    }
}
