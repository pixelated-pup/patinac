mod expr;

use inkwell::{
    basic_block::BasicBlock,
    values::{FunctionValue, PointerValue},
};

use ds::arena::SideArena;
use irs::{
    mir::{Func, Local, LocalId, Mir},
    ty::{DefId, TyContext},
};

use crate::{
    abi::{FuncSig, ParamAbi, PassMode},
    builder::Builder,
};

pub struct FuncContext<'funcs, 'bld, 'ext, 'm, 'ctx> {
    bldr: &'bld Builder<'ext, 'm, 'ctx>,
    funcs: &'funcs SideArena<DefId, (FunctionValue<'ctx>, FuncSig)>,
    mir_func: &'ext Func,
    llvm_func: FunctionValue<'ctx>,
    locals: SideArena<LocalId, PointerValue<'ctx>>,
    ret_block: BasicBlock<'ctx>,
}

impl<'funcs, 'bld, 'ext, 'm, 'ctx> FuncContext<'funcs, 'bld, 'ext, 'm, 'ctx> {
    pub fn emit(
        bldr: &'bld Builder<'ext, 'm, 'ctx>,
        mir: &'ext Mir,
        funcs: &'funcs SideArena<DefId, (FunctionValue<'ctx>, FuncSig)>,
        def: DefId,
    ) {
        let mir_func = mir.func(def);
        let (llvm_func, ref sig) = funcs[def];
        let mut locals = SideArena::new();

        Self::emit_prologue(bldr, sig, mir_func, llvm_func, &mut locals);
        let ret_block = Self::emit_epilogue(bldr, sig.ret, mir_func, llvm_func, &mut locals);

        Self {
            bldr,
            funcs,
            mir_func,
            llvm_func,
            locals,
            ret_block,
        }
        .emit_blocks();

        assert!(llvm_func.verify(true));
    }

    fn emit_prologue(
        bldr: &'bld Builder<'ext, 'm, 'ctx>,
        sig: &FuncSig,
        mir_func: &Func,
        llvm_func: FunctionValue<'ctx>,
        locals: &mut SideArena<LocalId, PointerValue<'ctx>>,
    ) -> BasicBlock<'ctx> {
        let build_alloca = |local: Local| {
            let layout = bldr.ty_ctx.layout_of(local.ty);
            bldr.alloca(layout.size, layout.align)
        };

        let block = bldr.add_block(llvm_func);
        bldr.position_after(block);

        let mut args = llvm_func.get_param_iter();
        let mut next_arg = || args.next().unwrap();
        let mut locals_iter = mir_func.locals.iter();

        let (ret_place, &ret_info) = locals_iter.next().unwrap();
        if let PassMode::Pointer(_) = sig.ret.mode {
            locals.insert(ret_place, next_arg().into_pointer_value());
        } else {
            let alloc = build_alloca(ret_info);
            locals.insert(ret_place, alloc);
        }

        for (param, (local, &info)) in sig.params.iter().zip(locals_iter.by_ref()) {
            match param.mode {
                PassMode::Ignore => {}
                PassMode::Direct(_) => {
                    let alloc = build_alloca(info);
                    bldr.store(alloc, next_arg());
                    locals.insert(local, alloc);
                }
                PassMode::Cast(cast, _) => {
                    let scratch = bldr.alloca(cast.size(), cast.align());
                    bldr.store(scratch, next_arg());

                    let alloc = build_alloca(info);
                    let layout = bldr.ty_ctx.layout_of(info.ty);
                    bldr.memcpy(alloc, scratch, layout.size, layout.align);

                    locals.insert(local, alloc);
                }
                PassMode::Pointer(_) | PassMode::Stack(_) => {
                    let arg = next_arg().into_pointer_value();
                    locals.insert(local, arg);
                }
            }
        }

        for (local, &info) in locals_iter {
            locals.insert(local, build_alloca(info));
        }

        block
    }

    fn emit_epilogue(
        bldr: &'bld Builder<'ext, 'm, 'ctx>,
        ret_abi: ParamAbi,
        mir_func: &Func,
        llvm_func: FunctionValue<'ctx>,
        locals: &mut SideArena<LocalId, PointerValue<'ctx>>,
    ) -> BasicBlock<'ctx> {
        let block = bldr.add_block(llvm_func);
        bldr.position_after(block);

        match ret_abi.mode {
            PassMode::Ignore | PassMode::Pointer(_) => bldr.ret_void(),
            PassMode::Direct(_) => {
                let place = locals[mir_func.ret_place()];
                let value = bldr.read(ret_abi.ty, place);
                bldr.ret(value);
            }
            PassMode::Cast(cast, _) => {
                let scratch = bldr.alloca(cast.size(), cast.align());
                let place = locals[mir_func.ret_place()];

                let layout = bldr.ty_ctx.layout_of(ret_abi.ty);
                bldr.memcpy(scratch, place, layout.size, layout.align);

                let value = bldr.load(cast.llvm_ty(bldr), scratch);
                bldr.ret(value);
            }
            PassMode::Stack(_) => unreachable!(),
        }

        block
    }

    fn ty_ctx(&self) -> &'ext TyContext {
        self.bldr.ty_ctx
    }
}
