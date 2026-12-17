use inkwell::{
    FloatPredicate, IntPredicate,
    basic_block::BasicBlock,
    values::{BasicMetadataValueEnum, BasicValueEnum, PointerValue},
};

use ds::arena::SideArena;
use irs::{
    mir::{
        Arg, BlockId, Callee, Expr, InfixOp, LitValue, Place, PrefixOp, Stmt, Terminator, Value,
    },
    ty::{DefId, Ty, TyId},
};

use crate::{
    abi::{FuncSig, PassMode},
    func::FuncContext,
};

impl<'st, 'ext, 'ctx> FuncContext<'st, '_, 'ext, '_, 'ctx> {
    fn place_ty(&self, place: &Place) -> TyId {
        match place.accesses.last() {
            Some(access) => access.ty,
            None => self.mir_func.local(place.base).ty,
        }
    }

    fn value_ty(&self, value: &Value) -> TyId {
        match value {
            Value::Read(place) => self.place_ty(place),
            Value::Lit(lit_value) => match lit_value {
                LitValue::Int(_) => self.ty_ctx().int(),
                LitValue::UInt(_) => self.ty_ctx().uint(),
                LitValue::Byte(_) => self.ty_ctx().byte(),
                LitValue::Float(_) => self.ty_ctx().float(),
                LitValue::Bool(_) => self.ty_ctx().bool(),
            },
            Value::Zst(ty) => *ty,
        }
    }

    pub(crate) fn emit_blocks(&self) {
        let mut blocks = SideArena::new();

        for block in self.mir_func.blocks.keys() {
            let llvm_block = self.emit_block_stmts(block);
            blocks.insert(block, llvm_block);
        }
        for block in self.mir_func.blocks.keys() {
            self.emit_block_term(&blocks, block);
        }
    }

    pub fn emit_block_stmts(&self, mir_block: BlockId) -> BasicBlock<'ctx> {
        let llvm_block = self.bldr.add_block(self.llvm_func);
        self.bldr.position_after(llvm_block);

        for stmt in &self.mir_func.block(mir_block).stmts {
            self.emit_stmt(stmt);
        }

        llvm_block
    }

    pub fn emit_block_term(&self, blocks: &SideArena<BlockId, BasicBlock<'ctx>>, block: BlockId) {
        self.bldr.position_after(blocks[block]);

        match self.mir_func.block(block).terminator() {
            Terminator::Goto(target) => self.bldr.br(blocks[*target]),
            Terminator::Switch {
                scrutinee,
                targets,
                default: otherwise,
            } => {
                let scrutinee = self.emit_value(scrutinee).into_int_value();
                let targets: Vec<_> = targets
                    .iter()
                    .map(|(value, block)| (self.bldr.const_u64(*value), blocks[*block]))
                    .collect();
                self.bldr.switch(scrutinee, &targets, blocks[*otherwise]);
            }
            Terminator::Return => self.bldr.br(self.ret_block),
            Terminator::Unreachable => self.bldr.unreachable(),
        }
    }

    pub(crate) fn emit_stmt(&self, stmt: &Stmt) {
        match stmt {
            Stmt::Assign { place, expr } => {
                let ty = self.place_ty(place);
                let place = self.emit_place(place);
                self.emit_expr(ty, place, expr);
            }
            Stmt::Drop(place) => {
                let ty = self.place_ty(place);
                let place = self.emit_place(place);
                self.bldr.drop(ty, place);
            }
            Stmt::Print(value) => self.emit_print(value),
        }
    }

    fn emit_expr(&self, ty: TyId, dst: PointerValue<'ctx>, expr: &Expr) {
        match expr {
            Expr::Val(value) => {
                let value = self.emit_value(value);
                self.bldr.write(ty, dst, value);
            }
            Expr::Copy(place) => {
                let place = self.emit_place(place);
                self.bldr.copy(ty, dst, place);
            }
            Expr::Infix(op, lhs, rhs) => {
                let value = self.emit_infix(*op, lhs, rhs);
                self.bldr.write(ty, dst, value);
            }
            Expr::Prefix(op, arg) => {
                let value = self.emit_prefix(*op, arg);
                self.bldr.write(ty, dst, value);
            }
            Expr::Call { callee, args } => self.emit_call(dst, callee, args),
            Expr::Closure { body, env } => self.emit_closure(dst, *body, env),
        }
    }

    fn emit_value(&self, value: &Value) -> BasicValueEnum<'ctx> {
        match value {
            Value::Read(place) => {
                let ty = self.place_ty(place);
                let place = self.emit_place(place);
                self.bldr.read(ty, place)
            }
            Value::Lit(lit) => self.emit_lit(*lit),
            Value::Zst(_) => self.bldr.ty_unit().get_poison().into(),
        }
    }

    fn emit_print(&self, value: &Value) {
        let printf = self.bldr.func_printf();

        let ty = self.value_ty(value);
        let format = match self.ty_ctx().ty(ty) {
            Ty::Int => "%lld\n",
            Ty::UInt => "%llu\n",
            Ty::Byte => "%hhu\n",
            Ty::Float => "%f\n",
            Ty::Bool => "%hhd\n",
            _ => todo!("Proper printing"),
        };
        let format = self.bldr.global_string(format);

        let value = self.emit_value(value);

        self.bldr.call(printf, None, &[format.into(), value.into()]);
    }

    fn emit_place(&self, place: &Place) -> PointerValue<'ctx> {
        let ty = self.place_ty(place);
        if self.ty_ctx().is_zst(ty) {
            let layout = self.ty_ctx().layout_of(ty);
            return self.bldr.const_ptr_dangling(layout.align);
        }

        let mut base = self.locals[place.base];
        let mut ty = self.mir_func.local(place.base).ty;

        for access in &place.accesses {
            base = self.bldr.field(ty, base, access.id);
            ty = access.ty;
        }

        base
    }

    fn emit_lit(&self, lit: LitValue) -> BasicValueEnum<'ctx> {
        match lit {
            LitValue::Int(value) => self.bldr.const_i64(value).into(),
            LitValue::UInt(value) => self.bldr.const_u64(value).into(),
            LitValue::Byte(value) => self.bldr.const_i8(value).into(),
            LitValue::Float(value) => self.bldr.const_f64(value).into(),
            LitValue::Bool(value) => self.bldr.const_bool(value).into(),
        }
    }

    fn emit_infix(&self, op: InfixOp, lhs: &Value, rhs: &Value) -> BasicValueEnum<'ctx> {
        let ty = self.value_ty(lhs);
        let lhs = self.emit_value(lhs);
        let rhs = self.emit_value(rhs);
        match op {
            InfixOp::Add => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.add_float(lhs, rhs),
                |[lhs, rhs], _| self.bldr.add_int(lhs, rhs),
            ),
            InfixOp::Sub => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.sub_float(lhs, rhs),
                |[lhs, rhs], _| self.bldr.sub_int(lhs, rhs),
            ),
            InfixOp::Mul => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.mul_float(lhs, rhs),
                |[lhs, rhs], _| self.bldr.mul_int(lhs, rhs),
            ),
            InfixOp::Div => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.div_float(lhs, rhs),
                |[lhs, rhs], signed| self.bldr.div_int(lhs, rhs, signed),
            ),
            op @ (InfixOp::Eqq | InfixOp::Neq) => {
                let equals = self.bldr.equals(ty, lhs, rhs);
                if op == InfixOp::Neq {
                    self.bldr.not(equals).into()
                } else {
                    equals.into()
                }
            }
            InfixOp::Gt => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.cmp_float(FloatPredicate::OGT, lhs, rhs),
                |[lhs, rhs], signed| {
                    use IntPredicate as IP;
                    let op = if signed { IP::SGT } else { IP::UGT };
                    self.bldr.cmp_int(op, lhs, rhs)
                },
            ),
            InfixOp::Lt => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.cmp_float(FloatPredicate::OLT, lhs, rhs),
                |[lhs, rhs], signed| {
                    use IntPredicate as IP;
                    let op = if signed { IP::SLT } else { IP::ULT };
                    self.bldr.cmp_int(op, lhs, rhs)
                },
            ),
            InfixOp::Geq => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.cmp_float(FloatPredicate::OGE, lhs, rhs),
                |[lhs, rhs], signed| {
                    use IntPredicate as IP;
                    let op = if signed { IP::SGE } else { IP::UGE };
                    self.bldr.cmp_int(op, lhs, rhs)
                },
            ),
            InfixOp::Leq => self.bldr.numeric_op(
                ty,
                [lhs, rhs],
                |[lhs, rhs]| self.bldr.cmp_float(FloatPredicate::OLE, lhs, rhs),
                |[lhs, rhs], signed| {
                    use IntPredicate as IP;
                    let op = if signed { IP::SLE } else { IP::ULE };
                    self.bldr.cmp_int(op, lhs, rhs)
                },
            ),
        }
    }

    fn emit_prefix(&self, op: PrefixOp, arg: &Value) -> BasicValueEnum<'ctx> {
        let ty = self.value_ty(arg);
        let arg = self.emit_value(arg);
        match op {
            PrefixOp::Not => self.bldr.not(arg.into_int_value()).into(),
            PrefixOp::Neg => self.bldr.numeric_op(
                ty,
                [arg],
                |[arg]| self.bldr.neg_float(arg),
                |[arg], _| self.bldr.neg_int(arg),
            ),
        }
    }

    fn emit_call(&self, dst: PointerValue<'ctx>, callee: &Callee, args: &[Arg]) {
        let sig = match callee {
            Callee::Direct(def) => &self.funcs[*def].1,
            Callee::Closure(value) => {
                let Ty::Func(params, ret_ty) = self.ty_ctx().ty(self.value_ty(value)) else {
                    unreachable!("ICE: Incorrect type for function callee");
                };
                &FuncSig::patina(self.ty_ctx(), params, *ret_ty, true)
            }
        };

        let param_count = sig.param_count();
        let mut llargs = Vec::with_capacity(param_count);

        if let PassMode::Pointer(_) = sig.ret.mode {
            llargs.push(dst.into());
        }

        for (i, arg) in args.iter().enumerate() {
            let abi = sig.params[i];
            match abi.mode {
                PassMode::Ignore => {}
                PassMode::Direct(_) => match arg {
                    Arg::Immut(value) => llargs.push(self.emit_value(value).into()),
                    Arg::Mut(_) => panic!("mutable argument passed directly"),
                },
                PassMode::Cast(cast, _) => {
                    // TODO: is there a better way? is this even correct?
                    let value = match arg {
                        Arg::Immut(value) => self.emit_value(value),
                        Arg::Mut(_) => panic!("mutable argument passed directly"),
                    };
                    let scratch = self.bldr.alloca(cast.size(), cast.align());
                    self.bldr.write(abi.ty, scratch, value);
                    let value = self.bldr.load(cast.llvm_ty(self.bldr), scratch);
                    llargs.push(value.into());
                }
                PassMode::Pointer(_) | PassMode::Stack(_) => {
                    let place = match arg {
                        Arg::Immut(value) => self.emit_value(value).into_pointer_value(),
                        Arg::Mut(place) => self.emit_place(place),
                    };
                    llargs.push(place.into());
                }
            }
        }

        let result = self.emit_call_inner(callee, sig, llargs);

        match sig.ret.mode {
            PassMode::Direct(_) => self.bldr.store(dst, result.unwrap()),
            PassMode::Cast(cast, _) => {
                let scratch = self.bldr.alloca(cast.size(), cast.align());
                self.bldr.store(scratch, result.unwrap());
                let layout = self.ty_ctx().layout_of(sig.ret.ty);
                self.bldr.memcpy(dst, scratch, layout.size, layout.align);
            }
            _ => {}
        }
    }

    fn emit_call_inner(
        &self,
        callee: &Callee,
        sig: &FuncSig,
        mut args: Vec<BasicMetadataValueEnum<'ctx>>,
    ) -> Option<BasicValueEnum<'ctx>> {
        match callee {
            Callee::Direct(def) => self.bldr.call(self.funcs[*def].0, Some(sig), &args),
            Callee::Closure(closure) => {
                let closure = self.emit_value(closure).into_pointer_value();

                // Extract environment from closure and add it to arguments.
                let env = self.bldr.load(self.bldr.ty_ptr(), closure);
                let env = self.bldr.gep(env.into_pointer_value(), 16);
                args.push(env.into());

                // Extract function pointer from closure and call it.
                let func = self.bldr.gep(closure, 8);
                let func = self.bldr.load(self.bldr.ty_ptr(), func);
                self.bldr
                    .call_indirect(func.into_pointer_value(), &sig, &args)
            }
        }
    }

    fn emit_closure(&self, dst: PointerValue<'ctx>, body: DefId, env: &Value) {
        let env_ty = self.value_ty(env);
        let env_layout = self.ty_ctx().layout_of(env_ty);
        let env_ptr = if env_layout.is_zst() {
            self.bldr.const_ptr_null()
        } else {
            let env_ptr = self.bldr.malloc(16 + env_layout.size, 8);

            // RC
            self.bldr.store(env_ptr, self.bldr.const_i64(0));
            // Drop function
            let Ty::Tuple(field_tys) = self.ty_ctx().ty(env_ty) else {
                panic!("invalid environment type");
            };
            let drop = self
                .bldr
                .fields_drop(env_ty, field_tys.iter().map(|(f, ty)| (f, *ty)))
                .as_global_value();
            self.bldr.store(self.bldr.gep(env_ptr, 8), drop);
            // Environment
            let env = self.emit_value(env);
            self.bldr.write(env_ty, self.bldr.gep(env_ptr, 16), env);

            env_ptr
        };

        self.bldr.store(dst, env_ptr);
        let func = self.funcs[body].0.as_global_value();
        self.bldr.store(self.bldr.gep(dst, 8), func);
    }
}
