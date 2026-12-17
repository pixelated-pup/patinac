use std::sync::OnceLock;

use ident::Ident;
use inkwell::{
    AtomicOrdering, AtomicRMWBinOp, IntPredicate,
    values::{FunctionValue, PointerValue},
};

use irs::ty::{FieldId, Param, TyContext, TyId};

use crate::{abi::FuncSig, builder::Builder};

impl<'ctx> Builder<'_, '_, 'ctx> {
    pub fn drop_func_sig(ty_ctx: &TyContext) -> &'static FuncSig {
        static SIG: OnceLock<FuncSig> = OnceLock::new();
        SIG.get_or_init(|| {
            FuncSig::patina(
                ty_ctx,
                &[Param {
                    ty: ty_ctx.ptr(),
                    mutable: false,
                }],
                ty_ctx.unit(),
                false,
            )
        })
    }

    pub fn copy_func_sig(ty_ctx: &TyContext) -> &'static FuncSig {
        static SIG: OnceLock<FuncSig> = OnceLock::new();
        SIG.get_or_init(|| {
            let ptr_param = Param {
                ty: ty_ctx.ptr(),
                mutable: false,
            };
            FuncSig::patina(ty_ctx, &[ptr_param, ptr_param], ty_ctx.unit(), false)
        })
    }

    pub fn equals_func_sig(ty_ctx: &TyContext) -> &'static FuncSig {
        static SIG: OnceLock<FuncSig> = OnceLock::new();
        SIG.get_or_init(|| {
            let ptr_param = Param {
                ty: ty_ctx.ptr(),
                mutable: false,
            };
            FuncSig::patina(ty_ctx, &[ptr_param, ptr_param], ty_ctx.bool(), false)
        })
    }

    pub fn fields_drop(
        &self,
        ty: TyId,
        fields: impl IntoIterator<Item = (FieldId, TyId)>,
    ) -> FunctionValue<'ctx> {
        self.func(
            &mangle::assoc_item_symbol(self.pkg, self.ty_ctx, ty, Ident::new("_drop")),
            Self::drop_func_sig(self.ty_ctx),
            |_, [base], [entry_block]| {
                self.position_after(entry_block);
                // Drop each field.
                for (id, field_ty) in fields.into_iter() {
                    let field_ptr = self.field(ty, base, id);
                    self.drop(field_ty, field_ptr);
                }
                self.ret_void();
            },
        )
    }

    pub fn fields_copy(
        &self,
        ty: TyId,
        fields: impl IntoIterator<Item = (FieldId, TyId)>,
    ) -> FunctionValue<'ctx> {
        self.func(
            &mangle::assoc_item_symbol(self.pkg, self.ty_ctx, ty, Ident::new("_copy")),
            Self::copy_func_sig(self.ty_ctx),
            |_, [dst, src], [entry_block]| {
                self.position_after(entry_block);

                // TODO: Remove use of trivial?
                if self.ty_ctx.is_trivial(ty) {
                    let layout = self.ty_ctx.layout_of(ty);
                    self.memcpy(dst, src, layout.size, layout.align);
                } else {
                    // If the fields aren't all trivial, we need to copy each one individually.
                    for (id, field_ty) in fields.into_iter() {
                        let dst = self.field(ty, dst, id);
                        let src = self.field(ty, src, id);

                        self.copy(field_ty, dst, src);
                    }
                }

                self.ret_void();
            },
        )
    }

    pub fn fields_equals(
        &self,
        ty: TyId,
        fields: impl IntoIterator<Item = (FieldId, TyId)>,
    ) -> FunctionValue<'ctx> {
        self.func(
            &mangle::assoc_item_symbol(self.pkg, self.ty_ctx, ty, Ident::new("_eq")),
            Self::equals_func_sig(self.ty_ctx),
            |func, [lhs, rhs], [entry_block, ne_block]| {
                self.position_after(entry_block);

                for (id, field_ty) in fields.into_iter() {
                    let lhs = self.field(ty, lhs, id);
                    let lhs = self.read(field_ty, lhs);

                    let rhs = self.field(ty, rhs, id);
                    let rhs = self.read(field_ty, rhs);

                    // If the fields are equal, continue to a new block for the next comparison, else branch to the not-equal block.
                    let equal = self.equals(field_ty, lhs, rhs);
                    let eq_block = self.add_block(func);
                    self.br_cond(equal, eq_block, ne_block);
                    self.position_after(eq_block);
                }

                self.ret(self.const_bool(true));

                ne_block.move_after(self.curr_block()).unwrap();
                self.position_after(ne_block);
                self.ret(self.const_bool(false));
            },
        )
    }

    pub fn closure_drop(&self) -> FunctionValue<'ctx> {
        self.func(
            "_PNR4_ptn12closure_drop",
            Self::drop_func_sig(self.ty_ctx),
            |_, [closure], [entry_block, decr_block, free_block, ret_block]| {
                self.position_after(entry_block);
                let env = self.load(self.ty_ptr(), closure).into_pointer_value();
                let is_null = self.cmp_int(IntPredicate::EQ, env, self.const_ptr_null());
                self.br_cond(is_null, ret_block, decr_block);

                self.position_after(decr_block);
                let old_rc = self.atomicrmw(
                    AtomicRMWBinOp::Sub,
                    env,
                    self.const_i64(1),
                    AtomicOrdering::Release,
                );
                let should_free = self.cmp_int(IntPredicate::EQ, old_rc, self.const_i64(1));
                self.br_cond(should_free, free_block, ret_block);

                self.position_after(free_block);
                self.fence(AtomicOrdering::Acquire);
                {
                    let drop = self.gep(env, 8);
                    let drop_sig = Self::drop_func_sig(self.ty_ctx);
                    let env = self.gep(env, 16);
                    self.call_indirect(drop, drop_sig, &[env.into()]);
                }
                self.call(self.func_free(), None, &[env.into()]);
                self.br(ret_block);

                self.position_after(ret_block);
                self.ret_void();
            },
        )
    }

    pub fn closure_copy(&self) -> FunctionValue<'ctx> {
        self.func(
            "_PNR4_ptn12closure_copy",
            Self::copy_func_sig(self.ty_ctx),
            |_, [dst, src]: [PointerValue<'ctx>; _], [entry_block, incr_block, ret_block]| {
                self.position_after(entry_block);
                self.memcpy(dst, src, 16, 8);
                let env = self.load(self.ty_ptr(), src).into_pointer_value();
                let is_null = self.cmp_int(IntPredicate::EQ, env, self.const_ptr_null());
                self.br_cond(is_null, ret_block, incr_block);

                self.position_after(incr_block);
                self.atomicrmw(
                    AtomicRMWBinOp::Add,
                    env,
                    self.const_i64(1),
                    AtomicOrdering::Monotonic,
                );
                self.br(ret_block);

                self.position_after(ret_block);
                self.ret_void();
            },
        )
    }
}
