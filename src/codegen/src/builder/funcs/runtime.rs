use inkwell::{
    IntPredicate, attributes::AttributeLoc, llvm_sys::LLVMCallConv, types::FunctionType,
    values::FunctionValue,
};
use irs::ty::Param;

use crate::{abi::FuncSig, builder::Builder};

// TODO: attrs

impl<'ctx> Builder<'_, '_, 'ctx> {
    pub fn func_malloc(&self) -> FunctionValue<'ctx> {
        let c_malloc = self.func_extern(
            "malloc",
            self.ty_ptr().fn_type(&[self.ty_i64().into()], false),
        );

        let sig = FuncSig::patina(
            self.ty_ctx,
            &[Param {
                ty: self.ty_ctx.uint(),
                mutable: false,
            }],
            self.ty_ctx.ptr(),
            false,
        );

        self.func(
            &symbol("malloc"),
            &sig,
            |_, [size], [entry_block, panic_block, ret_block]| {
                self.position_after(entry_block);
                let ptr = self
                    .call(c_malloc, None, &[size])
                    .unwrap()
                    .into_pointer_value();
                let is_null = self.cmp_int(IntPredicate::EQ, ptr, self.const_ptr_null());
                self.br_cond(is_null, panic_block, ret_block);

                self.position_after(panic_block);
                self.panic("allocation failed");

                self.position_after(ret_block);
                self.ret(ptr);
            },
        )
    }

    pub fn func_free(&self) -> FunctionValue<'ctx> {
        self.func_extern(
            "free",
            self.ty_void().fn_type(&[self.ty_ptr().into()], false),
        )
    }

    pub fn func_printf(&self) -> FunctionValue<'ctx> {
        self.func_extern(
            "printf",
            self.ty_i32().fn_type(&[self.ty_ptr().into()], true),
        )
    }

    pub fn func_abort(&self) -> FunctionValue<'ctx> {
        let abort = self.func_extern("abort", self.ty_void().fn_type(&[], false));
        abort.add_attribute(AttributeLoc::Function, self.noreturn());
        abort.add_attribute(AttributeLoc::Function, self.nounwind());
        abort
    }

    fn func_extern(&self, name: &str, ty: FunctionType<'ctx>) -> FunctionValue<'ctx> {
        if let Some(func) = self.module.get_function(name) {
            return func;
        }
        let func = self.module.add_function(name, ty, None);
        func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);
        func
    }
}

fn symbol(name: &str) -> String {
    format!("_PNR4_ptn{}{name}", name.len())
}
