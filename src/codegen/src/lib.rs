//! Generates LLVM-IR and emits object files from the [`Mir`].
//!
//! The entry point to this crate is the [`Codegen`] type, and the [`codegen`][Codegen::codegen] method on it.
//! Use the [`create_ctx`] function to acquire a [`Context`] for use in [`Codegen::new`].

#![allow(
    clippy::unwrap_used,
    reason = "A large number of Inkwell functions return Results for error conditions we don't want to recover from"
)]

mod abi;
mod attrs;
mod config;
mod exprs;
mod func;
mod funcs;

use foldhash::{HashMap, HashMapExt as _};
use inkwell::{
    AddressSpace, FloatPredicate, IntPredicate,
    attributes::AttributeLoc,
    basic_block::BasicBlock,
    builder::Builder,
    context::{AsContextRef, Context},
    llvm_sys::{
        LLVMCallConv,
        core::{LLVMByteTypeInContext, LLVMGetByteTypeWidth},
    },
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

use ds::arena::SideArena;
use irs::{
    Package,
    mir::{Func, LocalId, Mir},
    ty::{DefId, FieldId, Param, Ty, TyContext, TyId},
};

use abi::FuncSig;

pub use config::*;

use crate::abi::{ParamAbi, ParamAttrs, PassMode};

/// # Panics
/// Will panic if `target` is not a valid LLVM target triple.
pub fn emit(
    pkg: &Package,
    mir: &Mir,
    ty_ctx: &TyContext,
    opt_level: OptLevel,
    mode: CodegenMode,
    target: Target,
) {
    let ctx = Context::create();
    CodegenState::new(pkg, mir, ty_ctx, &ctx, target).emit(opt_level, mode);
}

struct CodegenState<'ext, 'ctx> {
    pkg: &'ext Package,
    mir: &'ext Mir,
    ty_ctx: &'ext TyContext,
    ctx: &'ctx Context,
    builder: Builder<'ctx>,
    module: Module<'ctx>,
    target: Target,
    funcs: SideArena<DefId, FunctionValue<'ctx>>,
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    /// Creates a new [`Codegen`] for a package with the given name.
    ///
    /// # Panics
    /// Panics if the target machine could not be created.
    fn new(
        pkg: &'ext Package,
        mir: &'ext Mir,
        ty_ctx: &'ext TyContext,
        ctx: &'ctx Context,
        target: Target,
    ) -> Self {
        Self {
            pkg,
            mir,
            ty_ctx,
            ctx,
            builder: ctx.create_builder(),
            module: ctx.create_module(&pkg.name),
            target,
            funcs: SideArena::new(),
        }
    }

    /// # Panics
    /// Panics if any functions are invalid, or if writing to the output file fails.
    fn emit(&mut self, opt_level: OptLevel, mode: CodegenMode) {
        for def in self.ty_ctx.defs() {
            let def_info = self.ty_ctx.def(def);

            let name = mangle::func_symbol(self.pkg, self.ty_ctx, def);
            let func_ty = self.func_ty(&def_info.params, def_info.ret_ty, false);

            let func = self.add_func(&name, func_ty, Linkage::Internal);
            self.funcs.insert(def, func);
        }

        if let Some(main) = self.ty_ctx.main() {
            let i32_ty = self.ctx.i32_type();
            let ty = i32_ty.fn_type(&[i32_ty.into(), self.ty_ptr().into()], false);
            let func = self.module.add_function("main", ty, None);
            func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);

            self.builder
                .position_at_end(self.ctx.append_basic_block(func, ""));
            self.build_call(self.funcs[main], &[]);
            self.builder
                .build_return(Some(&i32_ty.const_zero()))
                .unwrap();

            assert!(func.verify(true));
        }

        for def in self.ty_ctx.defs() {
            self.emit_func_body(def);
        }

        self.module.verify().unwrap();

        LLVMTarget::initialize_all(&InitializationConfig::default());
        let triple = self.target.triple();
        let target_machine = LLVMTarget::from_triple(&triple)
            .unwrap()
            .create_target_machine_from_options(&triple, TargetMachineOptions::default())
            .unwrap();

        self.module
            .set_data_layout(&target_machine.get_target_data().get_data_layout());
        self.module.set_triple(&self.target.triple());

        self.module
            .run_passes(
                &opt_level.opt_string(),
                &target_machine,
                PassBuilderOptions::create(),
            )
            .unwrap();

        match mode {
            CodegenMode::IRDump => self.module.print_to_stderr(),
            CodegenMode::Emit(path) => {
                target_machine
                    .write_to_file(&self.module, FileType::Object, &path)
                    .unwrap();
            }
            CodegenMode::Silent => {}
        }
    }

    fn emit_func_body(&mut self, def: DefId) {
        let func = self.mir.func(def);
        let llvm_func = self.funcs[def];

        let setup_block = self.ctx.append_basic_block(llvm_func, "");
        self.builder.position_at_end(setup_block);

        // Set up allocations for the locals.
        let mut args = llvm_func.get_param_iter();

        // First local is the return place.
        let ret_place = func.ret_place();
        if self.ty_ctx.is_indirect(self.ty_ctx.def(def).ret_ty) {
            self.vars
                .insert(ret_place, args.next().unwrap().into_pointer_value());
        } else {
            let alloc = self.build_local_alloca(func, ret_place);
            self.vars.insert(ret_place, alloc);
        }

        // The rest of the locals are either parameters, temporaries, or variables.
        for (local, info) in func.locals.iter().skip(1) {
            // We don't actually pass or allocate ZSTs.
            if self.ty_ctx.is_zst(info.ty) {
                continue;
            }

            let ptr = match args.next() {
                Some(arg) if info.mutable || self.ty_ctx.is_indirect(info.ty) => {
                    // Mutable or indirect-type parameters are already pointers.
                    arg.into_pointer_value()
                }
                Some(arg) => {
                    // Immutable, direct-type parameters need local allocations created.
                    let alloc = self.build_local_alloca(func, local);
                    self.build_store(info.ty, alloc, arg);
                    alloc
                }
                None => self.build_local_alloca(func, local),
            };

            self.vars.insert(local, ptr);
        }

        self.emit_blocks(def);

        assert!(llvm_func.verify(true));
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    fn build_call(
        &self,
        func: FunctionValue<'ctx>,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let call = self.builder.build_call(func, args, "").unwrap();
        call.set_call_convention(LLVMCallConv::LLVMCCallConv as u32);
        call.try_as_basic_value().basic()
    }

    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    fn build_indirect_call(
        &self,
        sig: FuncSig,
        ptr: PointerValue<'ctx>,
        args: &[BasicMetadataValueEnum<'ctx>],
    ) -> Option<BasicValueEnum<'ctx>> {
        let ty = sig.llvm_ty(self);
        let call = self.builder.build_indirect_call(ty, ptr, args, "").unwrap();
        call.set_call_convention(LLVMCallConv::LLVMFastCallConv as u32);
        call.try_as_basic_value().basic()
    }

    fn lower_ty(&self, ty: TyId) -> BasicTypeEnum<'ctx> {
        let layout = self.ty_ctx.layout_of(ty);
        match self.ty_ctx.get_ty(ty) {
            Ty::Int | Ty::UInt => self.ty_i64().as_basic_type_enum(),
            Ty::Byte => self.ty_i8().as_basic_type_enum(),
            Ty::Float => self.ty_f64().as_basic_type_enum(),
            Ty::Bool => self.ty_bool().as_basic_type_enum(),
            Ty::Tuple(elem_tys) => {
                let field_tys: Vec<_> = layout
                    .fields
                    .as_ref()
                    .expect("ICE: Tuple type with no field layout")
                    .order
                    .iter()
                    .map(|f| self.lower_ty(elem_tys[*f]))
                    .collect();
                self.ctx.struct_type(&field_tys, false).as_basic_type_enum()
            }
            Ty::Func(..) => self.ty_closure(),
            Ty::Named { fields, .. } => {
                let field_tys: Vec<_> = layout
                    .fields
                    .as_ref()
                    .expect("ICE: Tuple type with no field layout")
                    .order
                    .iter()
                    .map(|f| self.lower_ty(fields[*f].ty))
                    .collect();
                self.ctx.struct_type(&field_tys, false).as_basic_type_enum()
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variables in codegen"),
        }
    }

    fn ty_i64(&self) -> IntType<'ctx> {
        self.ctx.i64_type()
    }

    fn ty_i8(&self) -> IntType<'ctx> {
        self.ctx.i8_type()
    }

    fn ty_f64(&self) -> FloatType<'ctx> {
        self.ctx.f64_type()
    }

    fn ty_bool(&self) -> IntType<'ctx> {
        self.ctx.bool_type()
    }

    fn ty_ptr(&self) -> PointerType<'ctx> {
        self.ctx.ptr_type(AddressSpace::default())
    }

    fn ty_void(&self) -> VoidType<'ctx> {
        self.ctx.void_type()
    }

    fn ty_closure(&self) -> BasicTypeEnum<'ctx> {
        match self.ty_ptr().as_basic_type_enum() {
            BasicTypeEnum::ArrayType(array_type) => todo!(),
            BasicTypeEnum::FloatType(float_type) => todo!(),
            BasicTypeEnum::IntType(int_type) => todo!(),
            BasicTypeEnum::PointerType(pointer_type) => todo!(),
            BasicTypeEnum::StructType(struct_type) => todo!(),
            BasicTypeEnum::VectorType(vector_type) => todo!(),
            BasicTypeEnum::ScalableVectorType(scalable_vector_type) => todo!(),
        }

        self.ctx
            .struct_type(
                &[
                    // Function
                    self.ty_ptr().into(),
                    // Environment
                    self.ty_ptr().into(),
                    // Drop
                    self.ty_ptr().into(),
                    // Copy
                    self.ty_ptr().into(),
                ],
                false,
            )
            .as_basic_type_enum()
    }

    fn func_ty(&mut self, params: &[Param], ret_ty: TyId, env: bool) -> FunctionType<'ctx> {
        let mut param_tys: Vec<_> = params
            .iter()
            .filter_map(|p| {
                if self.ty_ctx.is_zst(p.ty) {
                    None // Skip passing ZSTs.
                } else if p.mutable || self.ty_ctx.is_indirect(p.ty) {
                    Some(self.ty_ptr().into()) // Pass by pointer for mutable parameters or indirect types.
                } else {
                    Some(self.lower_ty(p.ty).into()) // Pass by value otherwise.
                }
            })
            .collect();

        // Add parameter for environment if needed.
        if env {
            param_tys.push(self.ty_ptr().into());
        }

        // Add parameter for return pointer if needed.
        match self.ty_ctx.layout_of(ret_ty).pass_kind {
            PassKind::DontPass => self.ctx.void_type().fn_type(&param_tys, false),
            PassKind::ByPointer => {
                param_tys.insert(0, self.ty_ptr().into());
                self.ctx.void_type().fn_type(&param_tys, false)
            }
            PassKind::Direct => self.lower_ty(ret_ty).fn_type(&param_tys, false),
        }
    }

    fn const_i64_signed(&self, value: i64) -> IntValue<'ctx> {
        self.ty_i64().const_int(value.cast_unsigned(), false)
    }

    fn const_i64_unsigned(&self, value: u64) -> IntValue<'ctx> {
        self.ty_i64().const_int(value, false)
    }

    fn const_i8(&self, value: u8) -> IntValue<'ctx> {
        self.ty_i8().const_int(u64::from(value), false)
    }

    fn const_f64(&self, value: f64) -> FloatValue<'ctx> {
        self.ty_f64().const_float(value)
    }

    fn const_bool(&self, value: bool) -> IntValue<'ctx> {
        match value {
            true => self.ty_bool().const_all_ones(),
            false => self.ty_bool().const_zero(),
        }
    }

    fn const_null(&self) -> PointerValue<'ctx> {
        self.ty_ptr().const_null()
    }

    fn dangling(&self, ty: TyId) -> PointerValue<'ctx> {
        let align = self.ty_ctx.layout_of(ty).align;
        self.builder
            .build_int_to_ptr(self.const_i64_unsigned(align.into()), self.ty_ptr(), "")
            .unwrap()
    }

    fn build_local_alloca(&mut self, func: &'ext Func, local: LocalId) -> PointerValue<'ctx> {
        let local = func.local(local);

        let name = match local.ident {
            Some(ident) => &ident.str(),
            None => "",
        };

        let curr_block = self.curr_block();
        let head_block = self.curr_function().get_first_basic_block().unwrap();

        if let Some(first_instr) = head_block.get_first_instruction() {
            self.builder.position_before(&first_instr);
        } else {
            self.builder.position_at_end(head_block);
        }

        let layout = self.ty_ctx.layout_of(local.ty);
        let alloc = self
            .builder
            .build_alloca(self.ty_i8().array_type(layout.size), name)
            .unwrap();
        alloc
            .as_instruction_value()
            .unwrap()
            .set_alignment(layout.align)
            .unwrap();

        self.builder.position_at_end(curr_block);

        alloc
    }

    fn build_gep(&self, base: PointerValue<'ctx>, offset: u32) -> PointerValue<'ctx> {
        let offset = self.const_i64_unsigned(offset.into());
        unsafe {
            self.builder
                .build_in_bounds_gep(self.ty_i8(), base, &[offset], "")
                .unwrap()
        }
    }

    fn build_field(
        &self,
        ty: TyId,
        base: PointerValue<'ctx>,
        field: FieldId,
    ) -> PointerValue<'ctx> {
        let offset = self
            .ty_ctx
            .layout_of(ty)
            .fields
            .as_ref()
            .expect("Attempted to access a field of a type without fields")
            .offsets[field];
        self.build_gep(base, offset)
    }

    fn build_read(&mut self, ty: TyId, place: PointerValue<'ctx>) -> BasicValueEnum<'ctx> {
        match self.ty_ctx.get_ty(ty) {
            Ty::Int | Ty::UInt => self.builder.build_load(self.ty_i64(), place, "").unwrap(),
            Ty::Byte => self.builder.build_load(self.ty_i8(), place, "").unwrap(),
            Ty::Bool => self.builder.build_load(self.ty_bool(), place, "").unwrap(),
            Ty::Float => self.builder.build_load(self.ty_f64(), place, "").unwrap(),
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => place.as_basic_value_enum(),
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    fn build_store(&self, ty: TyId, dst: PointerValue<'ctx>, value: BasicValueEnum<'ctx>) {
        match self.ty_ctx.get_ty(ty) {
            // Avoid generating actual stores of ZST types.
            _ if self.ty_ctx.is_zst(ty) => {}
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => {
                self.builder.build_store(dst, value).unwrap();
            }
            Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => {
                self.build_memcpy(ty, dst, value.into_pointer_value())
            }
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        }
    }

    fn build_copy(&mut self, ty: TyId, src: PointerValue<'ctx>, dst: PointerValue<'ctx>) {
        match self.ty_ctx.get_ty(ty) {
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

    fn build_drop(&mut self, ty: TyId, place: PointerValue<'ctx>) {
        match self.ty_ctx.get_ty(ty) {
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

    fn build_equals(
        &mut self,
        ty: TyId,
        lhs: BasicValueEnum<'ctx>,
        rhs: BasicValueEnum<'ctx>,
    ) -> IntValue<'ctx> {
        match self.ty_ctx.get_ty(ty) {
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

    fn build_panic(&mut self, msg: &str) {
        let msg = self
            .builder
            .build_global_string_ptr(msg, "")
            .unwrap()
            .as_pointer_value();
        let panic = self.panic();
        self.build_call(panic, &[msg.into()]);
        self.builder.build_unreachable().unwrap();
    }

    fn build_malloc(&mut self, ty: TyId) -> PointerValue<'ctx> {
        let layout = self.ty_ctx.layout_of(ty);
        if layout.is_zst() {
            self.dangling(ty)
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

    fn build_memcpy(&self, ty: TyId, dst: PointerValue<'ctx>, src: PointerValue<'ctx>) {
        let layout = self.ty_ctx.layout_of(ty);
        let size = self.const_i64_unsigned(layout.size.into());
        self.builder
            .build_memcpy(dst, layout.align, src, layout.align, size)
            .unwrap();
    }

    /// # Panics
    /// Panics if the builder is not positioned.
    fn curr_block(&self) -> BasicBlock<'ctx> {
        self.builder.get_insert_block().unwrap()
    }

    /// # Panics
    /// Panics if the builder is not positioned, or is positioned but not within a function.
    fn curr_function(&self) -> FunctionValue<'ctx> {
        self.curr_block().get_parent().unwrap()
    }
}
