use inkwell::{
    llvm_sys::LLVMCallConv,
    module::Linkage,
    values::{FunctionValue, PointerValue},
};

use ds::arena::SideArena;
use irs::{
    mir::{Func, LocalId},
    ty::DefId,
};

use crate::{CodegenState, abi::FuncSig};

pub struct FunctionContext<'st, 'ext, 'ctx> {
    state: &'st mut CodegenState<'ext, 'ctx>,
    def: DefId,
    func_abi: FuncSig,
    mir_func: &'ext Func,
    llvm_func: FunctionValue<'ctx>,
    locals: SideArena<LocalId, PointerValue<'ctx>>,
}

impl<'st, 'ext, 'ctx> FunctionContext<'st, 'ext, 'ctx> {
    pub fn new(state: &'st mut CodegenState<'ext, 'ctx>, def: DefId) -> Self {
        let name = mangle::func_symbol(state.pkg, state.ty_ctx, def);

        let def_info = state.ty_ctx.def(def);
        let func_sig = state.func_sig(&def_info.params, def_info.ret_ty);

        let mir_func = state.mir.func(def);

        //let func_ty = func_abi.llvm_ty(state);
        let llvm_func = state.add_func(&name, &func_sig, Linkage::Internal);
        state.funcs.insert(def, llvm_func);

        Self {
            state,
            def,
            func_abi: func_sig,
            mir_func,
            llvm_func,
            locals: SideArena::new(),
        }
    }
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn add_func(&self, name: &str, abi: &FuncSig, linkage: Linkage) -> FunctionValue<'ctx> {
        let func = self
            .module
            .add_function(name, abi.llvm_ty(self), Some(linkage));
        func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);
        func.as_global_value().set_unnamed_addr(true);
        self.apply_attrs(func, abi);
        func
    }
}
