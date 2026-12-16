//! Generates LLVM-IR and emits object files from the [`Mir`].
//!
//! The entry point to this crate is the [`emit`] function.

#![allow(
    clippy::unwrap_used,
    reason = "A large number of Inkwell functions return Results for error conditions we don't want to recover from"
)]

mod abi;
mod builder;
mod config;
mod func;

use inkwell::{
    context::Context,
    llvm_sys::LLVMCallConv,
    module::Linkage,
    passes::PassBuilderOptions,
    targets::{FileType, InitializationConfig, Target as LLVMTarget, TargetMachineOptions},
};

use ds::arena::SideArena;
use irs::{Package, mir::Mir, ty::TyContext};

use abi::FuncSig;

pub use config::*;

use crate::{builder::Builder, func::FuncContext};

/// # Panics
/// Will panic if `target` is not a valid LLVM target triple.
pub fn emit(
    pkg: &Package,
    mir: &Mir,
    ty_ctx: &TyContext,
    opt_level: OptLevel,
    target: Target,
    mode: CodegenMode,
) {
    let ctx = Context::create();
    let module = ctx.create_module(&pkg.name);
    let bldr = Builder::new(pkg, ty_ctx, &ctx, &module);
    let mut funcs = SideArena::new();

    for def in ty_ctx.defs() {
        let def_info = ty_ctx.def(def);
        let name = mangle::func_symbol(pkg, ty_ctx, def);
        let func_sig = FuncSig::patina(ty_ctx, &def_info.params, def_info.ret_ty, false);
        let llvm_func = bldr.add_func(&name, &func_sig, Linkage::Internal);
        funcs.insert(def, (llvm_func, func_sig));
    }

    if let Some(main) = ty_ctx.main() {
        let i32 = bldr.ty_i32();
        let ty = i32.fn_type(&[i32.into(), bldr.ty_ptr().into()], false);
        let func = module.add_function("main", ty, None);
        func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);

        bldr.position_after(bldr.add_block(func));

        let (func, func_sig) = &funcs[main];
        bldr.call(*func, Some(func_sig), &[]);

        bldr.ret(i32.const_zero());

        assert!(func.verify(true));
    }

    for def in ty_ctx.defs() {
        let func_ctx = FuncContext::new(&bldr, mir, &funcs, def);
        func_ctx.emit_func_body();
    }

    module.verify().unwrap();

    LLVMTarget::initialize_all(&InitializationConfig::default());
    let triple = target.triple();
    let target_machine = LLVMTarget::from_triple(&triple)
        .unwrap()
        .create_target_machine_from_options(&triple, TargetMachineOptions::default())
        .unwrap();

    module.set_data_layout(&target_machine.get_target_data().get_data_layout());
    module.set_triple(&target.triple());

    module
        .run_passes(
            &opt_level.opt_string(),
            &target_machine,
            PassBuilderOptions::create(),
        )
        .unwrap();

    match mode {
        CodegenMode::IRDump => module.print_to_stderr(),
        CodegenMode::Emit(path) => {
            target_machine
                .write_to_file(&module, FileType::Object, &path)
                .unwrap();
        }
        CodegenMode::Silent => {}
    }
}
