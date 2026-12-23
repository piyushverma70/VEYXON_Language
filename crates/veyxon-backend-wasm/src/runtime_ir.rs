use std::fmt::Write as _;

/// Controls which internal runtime helpers are emitted into a `wasm32` LLVM module.
#[derive(Debug, Clone, Copy, Default)]
pub struct RuntimeNeeds {
    pub memcpy: bool,
    pub alloc: bool,
    pub str_rc: bool,
    pub str_concat: bool,
    pub str_eq: bool,
    pub str_cmp: bool,
    pub str_char_len: bool,
    pub str_contains: bool,
    pub str_starts_with: bool,
    pub str_ends_with: bool,
    pub list: bool,
    pub list_reverse: bool,
    pub list_contains: bool,
    pub map: bool,
}

/// Emit `vy_memcpy` and `vy_zero` with `no-builtin-*` attributes so `opt -O2` does not emit external libc symbols.
pub fn emit_mem_helpers(ir: &mut String) {
    let _ = writeln!(
        ir,
        r#"define internal void @vy_memcpy(ptr %dst, ptr %src, i32 %len) nounwind #9 {{
entry:
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %copy ]
  %done = icmp eq i32 %i, %len
  br i1 %done, label %exit, label %copy
copy:
  %sp = getelementptr inbounds i8, ptr %src, i32 %i
  %dp = getelementptr inbounds i8, ptr %dst, i32 %i
  %b = load i8, ptr %sp
  store i8 %b, ptr %dp
  %next = add i32 %i, 1
  br label %loop
exit:
  ret void
}}

define internal void @vy_zero(ptr %dst, i32 %len) nounwind #9 {{
entry:
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %fill ]
  %done = icmp eq i32 %i, %len
  br i1 %done, label %exit, label %fill
fill:
  %dp = getelementptr inbounds i8, ptr %dst, i32 %i
  store i8 0, ptr %dp
  %next = add i32 %i, 1
  br label %loop
exit:
  ret void
}}
"#
    );
}

/// Emit free-list heap allocator (`@vy_alloc`, `@vy_free`), leak counters, and `@vy_alloc_str`.
pub fn emit_alloc_helpers(
    ir: &mut String,
    f_ptr: &str,
    f_len: usize,
    oom_ptr: &str,
    oom_len: usize,
    bad_free_ptr: &str,
    bad_free_len: usize,
) {
    let _ = writeln!(
        ir,
        r#"define i32 @vy_live_allocs() nounwind {{
  %v = load i32, ptr @vy_live_allocs_g
  ret i32 %v
}}

define i32 @vy_alloc_count() nounwind {{
  %v = load i32, ptr @vy_alloc_count_g
  ret i32 %v
}}

define internal ptr @vy_alloc(i32 %req) nounwind {{
entry:
  %neg = icmp slt i32 %req, 0
  br i1 %neg, label %oom, label %min_chk
min_chk:
  %lt8 = icmp ult i32 %req, 8
  %min_sz = select i1 %lt8, i32 8, i32 %req
  %s0 = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %min_sz, i32 7)
  %s0_val = extractvalue {{ i32, i1 }} %s0, 0
  %s0_ovf = extractvalue {{ i32, i1 }} %s0, 1
  br i1 %s0_ovf, label %oom, label %align_ok
align_ok:
  %needed = and i32 %s0_val, -8
  br label %fl_loop
fl_loop:
  %prev_slot = phi ptr [ @vy_free_head, %align_ok ], [ %next_slot, %fl_next ]
  %blk = load ptr, ptr %prev_slot
  %is_null = icmp eq ptr %blk, null
  br i1 %is_null, label %bump_init, label %fl_check
fl_check:
  %blk_sz = load i32, ptr %blk
  %fits = icmp uge i32 %blk_sz, %needed
  br i1 %fits, label %fl_take, label %fl_next
fl_next:
  %next_slot = getelementptr inbounds i8, ptr %blk, i32 8
  br label %fl_loop
fl_take:
  %blk_payload = getelementptr inbounds i8, ptr %blk, i32 8
  %blk_next = load ptr, ptr %blk_payload
  %rem = sub i32 %blk_sz, %needed
  %can_split = icmp uge i32 %rem, 16
  br i1 %can_split, label %fl_split, label %fl_nosplit
fl_split:
  %split_hdr = getelementptr inbounds i8, ptr %blk_payload, i32 %needed
  %split_pay_sz = sub i32 %rem, 8
  store i32 %split_pay_sz, ptr %split_hdr
  %split_tag = getelementptr inbounds i8, ptr %split_hdr, i32 4
  store i32 0, ptr %split_tag
  %split_next = getelementptr inbounds i8, ptr %split_hdr, i32 8
  store ptr %blk_next, ptr %split_next
  store ptr %split_hdr, ptr %prev_slot
  store i32 %needed, ptr %blk
  br label %fl_done
fl_nosplit:
  store ptr %blk_next, ptr %prev_slot
  br label %fl_done
fl_done:
  %blk_tag = getelementptr inbounds i8, ptr %blk, i32 4
  store i32 1, ptr %blk_tag
  %lv0 = load i32, ptr @vy_live_allocs_g
  %lv1 = add i32 %lv0, 1
  store i32 %lv1, ptr @vy_live_allocs_g
  %ac0 = load i32, ptr @vy_alloc_count_g
  %ac1 = add i32 %ac0, 1
  store i32 %ac1, ptr @vy_alloc_count_g
  ret ptr %blk_payload
bump_init:
  %cur0 = load i32, ptr @vy_heap_cur
  %is_zero = icmp eq i32 %cur0, 0
  br i1 %is_zero, label %init_heap, label %have_cur
init_heap:
  %hbase = ptrtoint ptr @__heap_base to i32
  %hbase_a0 = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %hbase, i32 7)
  %hbase_a0v = extractvalue {{ i32, i1 }} %hbase_a0, 0
  %hbase_a0o = extractvalue {{ i32, i1 }} %hbase_a0, 1
  br i1 %hbase_a0o, label %oom, label %init_ok
init_ok:
  %hbase_align = and i32 %hbase_a0v, -8
  br label %have_cur
have_cur:
  %cur = phi i32 [ %cur0, %bump_init ], [ %hbase_align, %init_ok ]
  %hdr_plus = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %needed, i32 8)
  %tot_sz = extractvalue {{ i32, i1 }} %hdr_plus, 0
  %tot_ovf = extractvalue {{ i32, i1 }} %hdr_plus, 1
  br i1 %tot_ovf, label %oom, label %add_end
add_end:
  %end_res = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %cur, i32 %tot_sz)
  %end = extractvalue {{ i32, i1 }} %end_res, 0
  %end_ovf = extractvalue {{ i32, i1 }} %end_res, 1
  br i1 %end_ovf, label %oom, label %check_pages
check_pages:
  %pages = call i32 @llvm.wasm.memory.size.i32(i32 0)
  %full_4gb = icmp uge i32 %pages, 65536
  br i1 %full_4gb, label %bump_done, label %check_cap
check_cap:
  %bytes_cap = shl i32 %pages, 16
  %need_grow = icmp ugt i32 %end, %bytes_cap
  br i1 %need_grow, label %do_grow, label %bump_done
do_grow:
  %diff = sub i32 %end, %bytes_cap
  %hi = lshr i32 %diff, 16
  %rem_b = and i32 %diff, 65535
  %has_rem = icmp ne i32 %rem_b, 0
  %extra = zext i1 %has_rem to i32
  %add_pages = add i32 %hi, %extra
  %prev_p = call i32 @llvm.wasm.memory.grow.i32(i32 0, i32 %add_pages)
  %grow_fail = icmp eq i32 %prev_p, -1
  br i1 %grow_fail, label %oom, label %bump_done
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
bump_done:
  store i32 %end, ptr @vy_heap_cur
  %hdr_p = inttoptr i32 %cur to ptr
  store i32 %needed, ptr %hdr_p
  %tag_p = getelementptr inbounds i8, ptr %hdr_p, i32 4
  store i32 1, ptr %tag_p
  %blv0 = load i32, ptr @vy_live_allocs_g
  %blv1 = add i32 %blv0, 1
  store i32 %blv1, ptr @vy_live_allocs_g
  %bac0 = load i32, ptr @vy_alloc_count_g
  %bac1 = add i32 %bac0, 1
  store i32 %bac1, ptr @vy_alloc_count_g
  %pay = getelementptr inbounds i8, ptr %hdr_p, i32 8
  ret ptr %pay
}}

define internal void @vy_free(ptr %p) nounwind {{
entry:
  %is_null = icmp eq ptr %p, null
  br i1 %is_null, label %done, label %chk
chk:
  %hdr = getelementptr inbounds i8, ptr %p, i32 -8
  %tag_p = getelementptr inbounds i8, ptr %hdr, i32 4
  %tag = load i32, ptr %tag_p
  %ok_tag = icmp eq i32 %tag, 1
  %hdr_sz = load i32, ptr %hdr
  %ok_min = icmp uge i32 %hdr_sz, 8
  %sz_rem = and i32 %hdr_sz, 7
  %ok_align = icmp eq i32 %sz_rem, 0
  %hcur0 = load i32, ptr @vy_heap_cur
  %p_i = ptrtoint ptr %p to i32
  %end_res = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %p_i, i32 %hdr_sz)
  %end_val = extractvalue {{ i32, i1 }} %end_res, 0
  %end_ovf = extractvalue {{ i32, i1 }} %end_res, 1
  %ok_no_ovf = xor i1 %end_ovf, true
  %ok_bound = icmp ule i32 %end_val, %hcur0
  %ok1 = and i1 %ok_tag, %ok_min
  %ok2 = and i1 %ok_align, %ok_no_ovf
  %ok3 = and i1 %ok1, %ok2
  %ok = and i1 %ok3, %ok_bound
  br i1 %ok, label %do_free, label %bad
bad:
  call void @veyxon_host_trap(i32 10, {f_ptr}, i32 {f_len}, i32 1, i32 1, {bad_free_ptr}, i32 {bad_free_len})
  unreachable
do_free:
  store i32 0, ptr %tag_p
  %lv0 = load i32, ptr @vy_live_allocs_g
  %lv1 = sub i32 %lv0, 1
  store i32 %lv1, ptr @vy_live_allocs_g
  br label %find_pos
find_pos:
  %prev_slot = phi ptr [ @vy_free_head, %do_free ], [ %cur_next_slot, %find_next ]
  %prev_hdr = phi ptr [ null, %do_free ], [ %cur, %find_next ]
  %cur = load ptr, ptr %prev_slot
  %cur_null = icmp eq ptr %cur, null
  br i1 %cur_null, label %insert, label %chk_order
chk_order:
  %cur_gt = icmp ugt ptr %cur, %hdr
  br i1 %cur_gt, label %insert, label %find_next
find_next:
  %cur_next_slot = getelementptr inbounds i8, ptr %cur, i32 8
  br label %find_pos
insert:
  store ptr %cur, ptr %p
  store ptr %hdr, ptr %prev_slot
  %has_cur = icmp ne ptr %cur, null
  br i1 %has_cur, label %chk_right, label %chk_left
chk_right:
  %hdr_end = getelementptr inbounds i8, ptr %p, i32 %hdr_sz
  %adj_right = icmp eq ptr %hdr_end, %cur
  br i1 %adj_right, label %merge_right, label %chk_left
merge_right:
  %cur_sz = load i32, ptr %cur
  %cur_pay = getelementptr inbounds i8, ptr %cur, i32 8
  %cur_after = load ptr, ptr %cur_pay
  %r_extra = add i32 %cur_sz, 8
  %new_r_sz = add i32 %hdr_sz, %r_extra
  store i32 %new_r_sz, ptr %hdr
  store ptr %cur_after, ptr %p
  br label %chk_left
chk_left:
  %merged_sz = phi i32 [ %hdr_sz, %insert ], [ %hdr_sz, %chk_right ], [ %new_r_sz, %merge_right ]
  %merged_next = phi ptr [ %cur, %insert ], [ %cur, %chk_right ], [ %cur_after, %merge_right ]
  %has_prev = icmp ne ptr %prev_hdr, null
  br i1 %has_prev, label %try_left, label %chk_tail
try_left:
  %prev_sz = load i32, ptr %prev_hdr
  %prev_pay = getelementptr inbounds i8, ptr %prev_hdr, i32 8
  %prev_end = getelementptr inbounds i8, ptr %prev_pay, i32 %prev_sz
  %adj_left = icmp eq ptr %prev_end, %hdr
  br i1 %adj_left, label %merge_left, label %chk_tail
merge_left:
  %l_extra = add i32 %merged_sz, 8
  %new_l_sz = add i32 %prev_sz, %l_extra
  store i32 %new_l_sz, ptr %prev_hdr
  store ptr %merged_next, ptr %prev_pay
  br label %chk_tail
chk_tail:
  %final_blk = phi ptr [ %hdr, %chk_left ], [ %hdr, %try_left ], [ %prev_hdr, %merge_left ]
  %final_sz = phi i32 [ %merged_sz, %chk_left ], [ %merged_sz, %try_left ], [ %new_l_sz, %merge_left ]
  %final_next = phi ptr [ %merged_next, %chk_left ], [ %merged_next, %try_left ], [ %merged_next, %merge_left ]
  %is_last = icmp eq ptr %final_next, null
  br i1 %is_last, label %chk_heap_end, label %done
chk_heap_end:
  %hcur = load i32, ptr @vy_heap_cur
  %fb_i = ptrtoint ptr %final_blk to i32
  %tot_blk = add i32 %final_sz, 8
  %fb_end = add i32 %fb_i, %tot_blk
  %at_end = icmp eq i32 %fb_end, %hcur
  br i1 %at_end, label %shrink_heap, label %done
shrink_heap:
  %merged_with_prev = icmp eq ptr %final_blk, %prev_hdr
  br i1 %merged_with_prev, label %unlink_prev, label %unlink_cur
unlink_prev:
  br label %do_unlink_scan
do_unlink_scan:
  %uslot = phi ptr [ @vy_free_head, %unlink_prev ], [ %unext, %u_step ]
  %ublk = load ptr, ptr %uslot
  %u_eq = icmp eq ptr %ublk, %prev_hdr
  br i1 %u_eq, label %u_found, label %u_step
u_step:
  %unext = getelementptr inbounds i8, ptr %ublk, i32 8
  br label %do_unlink_scan
u_found:
  store ptr null, ptr %uslot
  store i32 %fb_i, ptr @vy_heap_cur
  br label %done
unlink_cur:
  store ptr null, ptr %prev_slot
  store i32 %fb_i, ptr @vy_heap_cur
  br label %done
done:
  ret void
}}

define ptr @vy_alloc_str(i32 %byte_len) nounwind {{
entry:
  %is_z = icmp eq i32 %byte_len, 0
  br i1 %is_z, label %ret_empty, label %alloc_dyn
ret_empty:
  ret ptr @.str_obj_empty
alloc_dyn:
  %sz_res = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %byte_len, i32 8)
  %sz = extractvalue {{ i32, i1 }} %sz_res, 0
  %ovf = extractvalue {{ i32, i1 }} %sz_res, 1
  br i1 %ovf, label %oom, label %do_alloc
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
do_alloc:
  %obj = call ptr @vy_alloc(i32 %sz)
  store i32 1, ptr %obj
  %lp = getelementptr inbounds i8, ptr %obj, i32 4
  store i32 %byte_len, ptr %lp
  ret ptr %obj
}}
"#,
        f_ptr = f_ptr,
        f_len = f_len,
        oom_ptr = oom_ptr,
        oom_len = oom_len,
        bad_free_ptr = bad_free_ptr,
        bad_free_len = bad_free_len
    );
}

/// Emit WASI allocator shims forwarding `@vy_alloc` / `@vy_free` / leak counters to
/// `veyxon-rt-wasi` (`std::alloc`), plus `@vy_alloc_str`.
pub fn emit_wasi_alloc_helpers(
    ir: &mut String,
    f_ptr: &str,
    f_len: usize,
    oom_ptr: &str,
    oom_len: usize,
) {
    let _ = writeln!(
        ir,
        r#"define i32 @vy_live_allocs() nounwind {{
  %v = call i32 @veyxon_wasi_live_allocs()
  ret i32 %v
}}

define i32 @vy_alloc_count() nounwind {{
  %v = call i32 @veyxon_wasi_alloc_count()
  ret i32 %v
}}

define internal ptr @vy_alloc(i32 %req) nounwind {{
  %p = call ptr @veyxon_wasi_alloc(i32 %req)
  ret ptr %p
}}

define internal void @vy_free(ptr %p) nounwind {{
  call void @veyxon_wasi_free(ptr %p)
  ret void
}}

define ptr @vy_alloc_str(i32 %byte_len) nounwind {{
entry:
  %is_z = icmp eq i32 %byte_len, 0
  br i1 %is_z, label %ret_empty, label %alloc_dyn
ret_empty:
  ret ptr @.str_obj_empty
alloc_dyn:
  %sz_res = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %byte_len, i32 8)
  %sz = extractvalue {{ i32, i1 }} %sz_res, 0
  %ovf = extractvalue {{ i32, i1 }} %sz_res, 1
  br i1 %ovf, label %oom, label %do_alloc
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
do_alloc:
  %obj = call ptr @vy_alloc(i32 %sz)
  store i32 1, ptr %obj
  %lp = getelementptr inbounds i8, ptr %obj, i32 4
  store i32 %byte_len, ptr %lp
  ret ptr %obj
}}
"#,
        f_ptr = f_ptr,
        f_len = f_len,
        oom_ptr = oom_ptr,
        oom_len = oom_len
    );
}

/// Emit UTF-8 string RC, concat, equality, comparison, char-length, and contains helpers.
pub fn emit_string_helpers(
    ir: &mut String,
    needs: RuntimeNeeds,
    f_ptr: &str,
    f_len: usize,
    oom_ptr: &str,
    oom_len: usize,
) {
    if needs.str_rc {
        let _ = writeln!(
            ir,
            r#"define internal ptr @vy_str_retain(ptr %s) nounwind {{
entry:
  %is_null = icmp eq ptr %s, null
  br i1 %is_null, label %done, label %chk
chk:
  %rc = load i32, ptr %s
  %imm = icmp eq i32 %rc, -1
  br i1 %imm, label %done, label %inc
inc:
  %rc1 = add i32 %rc, 1
  store i32 %rc1, ptr %s
  br label %done
done:
  ret ptr %s
}}

define internal void @vy_str_release(ptr %s) nounwind {{
entry:
  %is_null = icmp eq ptr %s, null
  br i1 %is_null, label %done, label %chk
chk:
  %rc = load i32, ptr %s
  %imm = icmp eq i32 %rc, -1
  br i1 %imm, label %done, label %dec
dec:
  %rc1 = sub i32 %rc, 1
  %drop = icmp eq i32 %rc1, 0
  br i1 %drop, label %do_free, label %store_rc
store_rc:
  store i32 %rc1, ptr %s
  br label %done
do_free:
  call void @vy_free(ptr %s)
  br label %done
done:
  ret void
}}
"#
        );
    }

    if needs.str_concat {
        let _ = writeln!(
            ir,
            r#"define internal ptr @vy_str_concat(ptr %a, ptr %b) nounwind {{
entry:
  %lap = getelementptr inbounds i8, ptr %a, i32 4
  %la = load i32, ptr %lap
  %lbp = getelementptr inbounds i8, ptr %b, i32 4
  %lb = load i32, ptr %lbp
  %tp = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %la, i32 %lb)
  %tot = extractvalue {{ i32, i1 }} %tp, 0
  %tov = extractvalue {{ i32, i1 }} %tp, 1
  br i1 %tov, label %oom, label %chk_z
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
chk_z:
  %is_z = icmp eq i32 %tot, 0
  br i1 %is_z, label %ret_empty, label %do_alloc
ret_empty:
  ret ptr @.str_obj_empty
do_alloc:
  %obj = call ptr @vy_alloc_str(i32 %tot)
  %dat = getelementptr inbounds i8, ptr %obj, i32 8
  %za = icmp eq i32 %la, 0
  br i1 %za, label %copy_b, label %copy_a
copy_a:
  %ap = getelementptr inbounds i8, ptr %a, i32 8
  call void @vy_memcpy(ptr %dat, ptr %ap, i32 %la)
  br label %copy_b
copy_b:
  %zb = icmp eq i32 %lb, 0
  br i1 %zb, label %done, label %do_copy_b
do_copy_b:
  %bp = getelementptr inbounds i8, ptr %b, i32 8
  %bdst = getelementptr inbounds i8, ptr %dat, i32 %la
  call void @vy_memcpy(ptr %bdst, ptr %bp, i32 %lb)
  br label %done
done:
  ret ptr %obj
}}
"#,
            f_ptr = f_ptr,
            f_len = f_len,
            oom_ptr = oom_ptr,
            oom_len = oom_len
        );
    }

    if needs.str_eq {
        let _ = writeln!(
            ir,
            r#"define internal i1 @vy_str_eq(ptr %a, ptr %b) nounwind {{
entry:
  %same = icmp eq ptr %a, %b
  br i1 %same, label %ret_true, label %check_len
check_len:
  %lap = getelementptr inbounds i8, ptr %a, i32 4
  %la = load i32, ptr %lap
  %lbp = getelementptr inbounds i8, ptr %b, i32 4
  %lb = load i32, ptr %lbp
  %len_eq = icmp eq i32 %la, %lb
  br i1 %len_eq, label %prep_cmp, label %ret_false
prep_cmp:
  %ap = getelementptr inbounds i8, ptr %a, i32 8
  %bp = getelementptr inbounds i8, ptr %b, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %prep_cmp ], [ %next, %step ]
  %done = icmp eq i32 %i, %la
  br i1 %done, label %ret_true, label %cmp_byte
cmp_byte:
  %pa = getelementptr inbounds i8, ptr %ap, i32 %i
  %pb = getelementptr inbounds i8, ptr %bp, i32 %i
  %ba = load i8, ptr %pa
  %bb = load i8, ptr %pb
  %beq = icmp eq i8 %ba, %bb
  br i1 %beq, label %step, label %ret_false
step:
  %next = add i32 %i, 1
  br label %loop
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}
"#
        );
    }

    if needs.str_cmp {
        let _ = writeln!(
            ir,
            r#"define internal i32 @vy_str_cmp(ptr %a, ptr %b) nounwind {{
entry:
  %same = icmp eq ptr %a, %b
  br i1 %same, label %ret_eq, label %prep
prep:
  %lap = getelementptr inbounds i8, ptr %a, i32 4
  %la = load i32, ptr %lap
  %lbp = getelementptr inbounds i8, ptr %b, i32 4
  %lb = load i32, ptr %lbp
  %a_lt_b = icmp ult i32 %la, %lb
  %min_len = select i1 %a_lt_b, i32 %la, i32 %lb
  %ap = getelementptr inbounds i8, ptr %a, i32 8
  %bp = getelementptr inbounds i8, ptr %b, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %prep ], [ %next, %step ]
  %done = icmp eq i32 %i, %min_len
  br i1 %done, label %cmp_len, label %cmp_byte
cmp_byte:
  %pa = getelementptr inbounds i8, ptr %ap, i32 %i
  %pb = getelementptr inbounds i8, ptr %bp, i32 %i
  %ba = load i8, ptr %pa
  %bb = load i8, ptr %pb
  %lt = icmp ult i8 %ba, %bb
  br i1 %lt, label %ret_lt, label %chk_gt
chk_gt:
  %gt = icmp ugt i8 %ba, %bb
  br i1 %gt, label %ret_gt, label %step
step:
  %next = add i32 %i, 1
  br label %loop
cmp_len:
  %len_lt = icmp ult i32 %la, %lb
  br i1 %len_lt, label %ret_lt, label %chk_len_gt
chk_len_gt:
  %len_gt = icmp ugt i32 %la, %lb
  br i1 %len_gt, label %ret_gt, label %ret_eq
ret_lt:
  ret i32 -1
ret_eq:
  ret i32 0
ret_gt:
  ret i32 1
}}
"#
        );
    }

    if needs.str_char_len {
        let _ = writeln!(
            ir,
            r#"define internal i32 @vy_str_char_len(ptr %s) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %s, i32 4
  %len = load i32, ptr %lp
  %dp = getelementptr inbounds i8, ptr %s, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %step ]
  %cnt = phi i32 [ 0, %entry ], [ %cnt1, %step ]
  %done = icmp eq i32 %i, %len
  br i1 %done, label %exit, label %step
step:
  %bp = getelementptr inbounds i8, ptr %dp, i32 %i
  %b = load i8, ptr %bp
  %masked = and i8 %b, -64
  %is_lead = icmp ne i8 %masked, -128
  %inc = zext i1 %is_lead to i32
  %cnt1 = add i32 %cnt, %inc
  %next = add i32 %i, 1
  br label %loop
exit:
  ret i32 %cnt
}}
"#
        );
    }

    if needs.str_contains {
        let _ = writeln!(
            ir,
            r#"define internal i1 @vy_str_contains(ptr %h, ptr %n) nounwind {{
entry:
  %hlp = getelementptr inbounds i8, ptr %h, i32 4
  %hlen = load i32, ptr %hlp
  %nlp = getelementptr inbounds i8, ptr %n, i32 4
  %nlen = load i32, ptr %nlp
  %nz = icmp eq i32 %nlen, 0
  br i1 %nz, label %ret_true, label %chk_fit
chk_fit:
  %too_big = icmp ugt i32 %nlen, %hlen
  br i1 %too_big, label %ret_false, label %prep
prep:
  %max_start = sub i32 %hlen, %nlen
  %hp = getelementptr inbounds i8, ptr %h, i32 8
  %np = getelementptr inbounds i8, ptr %n, i32 8
  br label %outer
outer:
  %i = phi i32 [ 0, %prep ], [ %i_next, %outer_next ]
  %done = icmp ugt i32 %i, %max_start
  br i1 %done, label %ret_false, label %inner
inner:
  %j = phi i32 [ 0, %outer ], [ %j_next, %inner_step ]
  %matched = icmp eq i32 %j, %nlen
  br i1 %matched, label %ret_true, label %cmp_bytes
cmp_bytes:
  %h_idx = add i32 %i, %j
  %h_bp = getelementptr inbounds i8, ptr %hp, i32 %h_idx
  %n_bp = getelementptr inbounds i8, ptr %np, i32 %j
  %hb = load i8, ptr %h_bp
  %nb = load i8, ptr %n_bp
  %eq = icmp eq i8 %hb, %nb
  br i1 %eq, label %inner_step, label %outer_next
inner_step:
  %j_next = add i32 %j, 1
  br label %inner
outer_next:
  %i_next = add i32 %i, 1
  br label %outer
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}
"#
        );
    }
    if needs.str_starts_with {
        let _ = writeln!(
            ir,
            r#"define internal i1 @vy_str_starts_with(ptr %s, ptr %p) nounwind {{
entry:
  %slp = getelementptr inbounds i8, ptr %s, i32 4
  %slen = load i32, ptr %slp
  %plp = getelementptr inbounds i8, ptr %p, i32 4
  %plen = load i32, ptr %plp
  %too_big = icmp ugt i32 %plen, %slen
  br i1 %too_big, label %ret_false, label %prep
prep:
  %sp = getelementptr inbounds i8, ptr %s, i32 8
  %pp = getelementptr inbounds i8, ptr %p, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %prep ], [ %next, %step ]
  %done = icmp eq i32 %i, %plen
  br i1 %done, label %ret_true, label %cmp_byte
cmp_byte:
  %s_bp = getelementptr inbounds i8, ptr %sp, i32 %i
  %p_bp = getelementptr inbounds i8, ptr %pp, i32 %i
  %sb = load i8, ptr %s_bp
  %pb = load i8, ptr %p_bp
  %eq = icmp eq i8 %sb, %pb
  br i1 %eq, label %step, label %ret_false
step:
  %next = add i32 %i, 1
  br label %loop
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}
"#
        );
    }

    if needs.str_ends_with {
        let _ = writeln!(
            ir,
            r#"define internal i1 @vy_str_ends_with(ptr %s, ptr %p) nounwind {{
entry:
  %slp = getelementptr inbounds i8, ptr %s, i32 4
  %slen = load i32, ptr %slp
  %plp = getelementptr inbounds i8, ptr %p, i32 4
  %plen = load i32, ptr %plp
  %too_big = icmp ugt i32 %plen, %slen
  br i1 %too_big, label %ret_false, label %prep
prep:
  %off = sub i32 %slen, %plen
  %sp0 = getelementptr inbounds i8, ptr %s, i32 8
  %sp = getelementptr inbounds i8, ptr %sp0, i32 %off
  %pp = getelementptr inbounds i8, ptr %p, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %prep ], [ %next, %step ]
  %done = icmp eq i32 %i, %plen
  br i1 %done, label %ret_true, label %cmp_byte
cmp_byte:
  %s_bp = getelementptr inbounds i8, ptr %sp, i32 %i
  %p_bp = getelementptr inbounds i8, ptr %pp, i32 %i
  %sb = load i8, ptr %s_bp
  %pb = load i8, ptr %p_bp
  %eq = icmp eq i8 %sb, %pb
  br i1 %eq, label %step, label %ret_false
step:
  %next = add i32 %i, 1
  br label %loop
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}
"#
        );
    }
}

/// Emit dynamic homogeneous List helpers (`%VeyxonWasmList = { i32 rc, i32 len, i32 cap, ptr data }`).
pub fn emit_list_helpers(
    ir: &mut String,
    f_ptr: &str,
    f_len: usize,
    oom_ptr: &str,
    oom_len: usize,
    oob_ptr: &str,
    oob_len: usize,
    empty_pop_ptr: &str,
    empty_pop_len: usize,
) {
    let _ = writeln!(
        ir,
        r#"define internal ptr @vy_list_new(i32 %init_cap, i32 %elem_size) nounwind {{
entry:
  %obj = call ptr @vy_alloc(i32 16)
  store i32 1, ptr %obj
  %lp = getelementptr inbounds i8, ptr %obj, i32 4
  store i32 0, ptr %lp
  %cp = getelementptr inbounds i8, ptr %obj, i32 8
  store i32 %init_cap, ptr %cp
  %dp = getelementptr inbounds i8, ptr %obj, i32 12
  %has_cap = icmp sgt i32 %init_cap, 0
  br i1 %has_cap, label %alloc_buf, label %no_buf
no_buf:
  store ptr null, ptr %dp
  ret ptr %obj
alloc_buf:
  %m = call {{ i32, i1 }} @llvm.umul.with.overflow.i32(i32 %init_cap, i32 %elem_size)
  %bytes = extractvalue {{ i32, i1 }} %m, 0
  %ovf = extractvalue {{ i32, i1 }} %m, 1
  br i1 %ovf, label %oom, label %do_buf
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
do_buf:
  %buf = call ptr @vy_alloc(i32 %bytes)
  store ptr %buf, ptr %dp
  ret ptr %obj
}}

define internal ptr @vy_list_retain(ptr %l) nounwind {{
entry:
  %is_null = icmp eq ptr %l, null
  br i1 %is_null, label %done, label %inc
inc:
  %rc = load i32, ptr %l
  %rc1 = add i32 %rc, 1
  store i32 %rc1, ptr %l
  br label %done
done:
  ret ptr %l
}}

define internal void @vy_list_release(ptr %l, i32 %heap_desc) nounwind {{
entry:
  %is_null = icmp eq ptr %l, null
  br i1 %is_null, label %done, label %dec
dec:
  %rc = load i32, ptr %l
  %rc1 = sub i32 %rc, 1
  %drop = icmp eq i32 %rc1, 0
  br i1 %drop, label %free_elems_chk, label %store_rc
store_rc:
  store i32 %rc1, ptr %l
  br label %done
free_elems_chk:
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %str_flag = icmp ne i32 %heap_desc, 0
  br i1 %str_flag, label %drop_strs, label %free_buf
drop_strs:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  br label %loop
loop:
  %i = phi i32 [ 0, %drop_strs ], [ %next, %rel_done ]
  %end = icmp eq i32 %i, %len
  br i1 %end, label %free_buf, label %step
step:
  %off = mul i32 %i, 4
  %ep = getelementptr inbounds i8, ptr %data, i32 %off
  %s = load ptr, ptr %ep
  %is_str_elem = icmp eq i32 %heap_desc, 1
  br i1 %is_str_elem, label %rel_str, label %rel_list
rel_str:
  call void @vy_str_release(ptr %s)
  br label %rel_done
rel_list:
  %inner_desc = sub i32 %heap_desc, 2
  call void @vy_list_release(ptr %s, i32 %inner_desc)
  br label %rel_done
rel_done:
  %next = add i32 %i, 1
  br label %loop
free_buf:
  call void @vy_free(ptr %data)
  call void @vy_free(ptr %l)
  br label %done
done:
  ret void
}}

define internal i64 @vy_list_read_slot(ptr %data, i32 %idx, i32 %elem_size) nounwind {{
entry:
  %is1 = icmp eq i32 %elem_size, 1
  br i1 %is1, label %r1, label %chk4
r1:
  %p1 = getelementptr inbounds i8, ptr %data, i32 %idx
  %v1 = load i8, ptr %p1
  %z1 = zext i8 %v1 to i64
  ret i64 %z1
chk4:
  %is4 = icmp eq i32 %elem_size, 4
  br i1 %is4, label %r4, label %r8
r4:
  %off4 = mul i32 %idx, 4
  %p4 = getelementptr inbounds i8, ptr %data, i32 %off4
  %v4 = load i32, ptr %p4
  %z4 = zext i32 %v4 to i64
  ret i64 %z4
r8:
  %off8 = mul i32 %idx, 8
  %p8 = getelementptr inbounds i8, ptr %data, i32 %off8
  %v8 = load i64, ptr %p8
  ret i64 %v8
}}

define internal void @vy_list_write_slot(ptr %data, i32 %idx, i32 %elem_size, i64 %val) nounwind {{
entry:
  %is1 = icmp eq i32 %elem_size, 1
  br i1 %is1, label %w1, label %chk4
w1:
  %p1 = getelementptr inbounds i8, ptr %data, i32 %idx
  %t1 = trunc i64 %val to i8
  store i8 %t1, ptr %p1
  ret void
chk4:
  %is4 = icmp eq i32 %elem_size, 4
  br i1 %is4, label %w4, label %w8
w4:
  %off4 = mul i32 %idx, 4
  %p4 = getelementptr inbounds i8, ptr %data, i32 %off4
  %t4 = trunc i64 %val to i32
  store i32 %t4, ptr %p4
  ret void
w8:
  %off8 = mul i32 %idx, 8
  %p8 = getelementptr inbounds i8, ptr %data, i32 %off8
  store i64 %val, ptr %p8
  ret void
}}

define internal ptr @vy_list_ensure_unique(ptr %l, i32 %elem_size, i32 %heap_desc) nounwind {{
entry:
  %rc = load i32, ptr %l
  %uniq = icmp eq i32 %rc, 1
  br i1 %uniq, label %ret_same, label %clone
ret_same:
  ret ptr %l
clone:
  %rc1 = sub i32 %rc, 1
  store i32 %rc1, ptr %l
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %nl = call ptr @vy_list_new(i32 %len, i32 %elem_size)
  %nlp = getelementptr inbounds i8, ptr %nl, i32 4
  store i32 %len, ptr %nlp
  %has_elems = icmp sgt i32 %len, 0
  br i1 %has_elems, label %copy_data, label %done
copy_data:
  %odp = getelementptr inbounds i8, ptr %l, i32 12
  %odata = load ptr, ptr %odp
  %ndp = getelementptr inbounds i8, ptr %nl, i32 12
  %ndata = load ptr, ptr %ndp
  %bytes = mul i32 %len, %elem_size
  call void @vy_memcpy(ptr %ndata, ptr %odata, i32 %bytes)
  %str_flag = icmp ne i32 %heap_desc, 0
  br i1 %str_flag, label %ret_loop, label %done
ret_loop:
  %i = phi i32 [ 0, %copy_data ], [ %next, %ret_done ]
  %end = icmp eq i32 %i, %len
  br i1 %end, label %done, label %ret_step
ret_step:
  %off = mul i32 %i, 4
  %ep = getelementptr inbounds i8, ptr %ndata, i32 %off
  %s = load ptr, ptr %ep
  %is_str_elem = icmp eq i32 %heap_desc, 1
  br i1 %is_str_elem, label %ret_str, label %ret_list
ret_str:
  %unused = call ptr @vy_str_retain(ptr %s)
  br label %ret_done
ret_list:
  %unused_l = call ptr @vy_list_retain(ptr %s)
  br label %ret_done
ret_done:
  %next = add i32 %i, 1
  br label %ret_loop
done:
  ret ptr %nl
}}

define internal void @vy_list_reserve(ptr %l, i32 %min_cap, i32 %elem_size) nounwind {{
entry:
  %cp = getelementptr inbounds i8, ptr %l, i32 8
  %cap = load i32, ptr %cp
  %enough = icmp sge i32 %cap, %min_cap
  br i1 %enough, label %done, label %grow
grow:
  %d = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %cap, i32 %cap)
  %d_val = extractvalue {{ i32, i1 }} %d, 0
  %d_ovf = extractvalue {{ i32, i1 }} %d, 1
  %doubled = select i1 %d_ovf, i32 %min_cap, i32 %d_val
  %lt_min = icmp slt i32 %doubled, %min_cap
  %c1 = select i1 %lt_min, i32 %min_cap, i32 %doubled
  %lt_4 = icmp slt i32 %c1, 4
  %new_cap = select i1 %lt_4, i32 4, i32 %c1
  %m = call {{ i32, i1 }} @llvm.umul.with.overflow.i32(i32 %new_cap, i32 %elem_size)
  %bytes = extractvalue {{ i32, i1 }} %m, 0
  %ovf = extractvalue {{ i32, i1 }} %m, 1
  br i1 %ovf, label %oom, label %alloc_new
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
alloc_new:
  %ndata = call ptr @vy_alloc(i32 %bytes)
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %odata = load ptr, ptr %dp
  %has = icmp sgt i32 %len, 0
  br i1 %has, label %do_copy, label %swap
do_copy:
  %cbytes = mul i32 %len, %elem_size
  call void @vy_memcpy(ptr %ndata, ptr %odata, i32 %cbytes)
  br label %swap
swap:
  call void @vy_free(ptr %odata)
  store i32 %new_cap, ptr %cp
  store ptr %ndata, ptr %dp
  br label %done
done:
  ret void
}}

define internal i64 @vy_list_get(ptr %l, i32 %idx, i32 %elem_size, i32 %heap_desc, ptr %file, i32 %flen, i32 %line, i32 %col) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %neg = icmp slt i32 %idx, 0
  %ge = icmp sge i32 %idx, %len
  %bad = or i1 %neg, %ge
  br i1 %bad, label %trap_oob, label %ok
trap_oob:
  call void @veyxon_host_trap(i32 13, ptr %file, i32 %flen, i32 %line, i32 %col, {oob_ptr}, i32 {oob_len})
  unreachable
ok:
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %val = call i64 @vy_list_read_slot(ptr %data, i32 %idx, i32 %elem_size)
  %str_flag = icmp ne i32 %heap_desc, 0
  br i1 %str_flag, label %ret_s, label %done
ret_s:
  %vi = trunc i64 %val to i32
  %sp = inttoptr i32 %vi to ptr
  %is_str_elem = icmp eq i32 %heap_desc, 1
  br i1 %is_str_elem, label %ret_str, label %ret_list
ret_str:
  %unused = call ptr @vy_str_retain(ptr %sp)
  br label %done
ret_list:
  %unused_l = call ptr @vy_list_retain(ptr %sp)
  br label %done
done:
  ret i64 %val
}}

define internal void @vy_list_set(ptr %l, i32 %idx, i64 %val, i32 %elem_size, i32 %heap_desc, ptr %file, i32 %flen, i32 %line, i32 %col) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %neg = icmp slt i32 %idx, 0
  %ge = icmp sge i32 %idx, %len
  %bad = or i1 %neg, %ge
  br i1 %bad, label %trap_oob, label %ok
trap_oob:
  call void @veyxon_host_trap(i32 13, ptr %file, i32 %flen, i32 %line, i32 %col, {oob_ptr}, i32 {oob_len})
  unreachable
ok:
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %str_flag = icmp ne i32 %heap_desc, 0
  br i1 %str_flag, label %rc_swap, label %write
rc_swap:
  %nvi = trunc i64 %val to i32
  %nsp = inttoptr i32 %nvi to ptr
  %is_str_elem = icmp eq i32 %heap_desc, 1
  br i1 %is_str_elem, label %ret_new_str, label %ret_new_list
ret_new_str:
  %unused = call ptr @vy_str_retain(ptr %nsp)
  br label %rel_old
ret_new_list:
  %unused_l = call ptr @vy_list_retain(ptr %nsp)
  br label %rel_old
rel_old:
  %old = call i64 @vy_list_read_slot(ptr %data, i32 %idx, i32 %elem_size)
  %ovi = trunc i64 %old to i32
  %osp = inttoptr i32 %ovi to ptr
  br i1 %is_str_elem, label %rel_old_str, label %rel_old_list
rel_old_str:
  call void @vy_str_release(ptr %osp)
  br label %write
rel_old_list:
  %inner_desc = sub i32 %heap_desc, 2
  call void @vy_list_release(ptr %osp, i32 %inner_desc)
  br label %write
write:
  call void @vy_list_write_slot(ptr %data, i32 %idx, i32 %elem_size, i64 %val)
  ret void
}}

define internal void @vy_list_push(ptr %l, i64 %val, i32 %elem_size, i32 %heap_desc) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %new_len = add i32 %len, 1
  call void @vy_list_reserve(ptr %l, i32 %new_len, i32 %elem_size)
  %str_flag = icmp ne i32 %heap_desc, 0
  br i1 %str_flag, label %ret_s, label %write
ret_s:
  %vi = trunc i64 %val to i32
  %sp = inttoptr i32 %vi to ptr
  %is_str_elem = icmp eq i32 %heap_desc, 1
  br i1 %is_str_elem, label %ret_str, label %ret_list
ret_str:
  %unused = call ptr @vy_str_retain(ptr %sp)
  br label %write
ret_list:
  %unused_l = call ptr @vy_list_retain(ptr %sp)
  br label %write
write:
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  call void @vy_list_write_slot(ptr %data, i32 %len, i32 %elem_size, i64 %val)
  store i32 %new_len, ptr %lp
  ret void
}}

define internal i64 @vy_list_pop(ptr %l, i32 %elem_size, ptr %file, i32 %flen, i32 %line, i32 %col) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %empty = icmp eq i32 %len, 0
  br i1 %empty, label %trap_emp, label %ok
trap_emp:
  call void @veyxon_host_trap(i32 13, ptr %file, i32 %flen, i32 %line, i32 %col, {empty_pop_ptr}, i32 {empty_pop_len})
  unreachable
ok:
  %new_len = sub i32 %len, 1
  store i32 %new_len, ptr %lp
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %val = call i64 @vy_list_read_slot(ptr %data, i32 %new_len, i32 %elem_size)
  ret i64 %val
}}

define internal i64 @vy_list_remove(ptr %l, i32 %idx, i32 %elem_size, ptr %file, i32 %flen, i32 %line, i32 %col) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %neg = icmp slt i32 %idx, 0
  %ge = icmp sge i32 %idx, %len
  %bad = or i1 %neg, %ge
  br i1 %bad, label %trap_oob, label %ok
trap_oob:
  call void @veyxon_host_trap(i32 13, ptr %file, i32 %flen, i32 %line, i32 %col, {oob_ptr}, i32 {oob_len})
  unreachable
ok:
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %val = call i64 @vy_list_read_slot(ptr %data, i32 %idx, i32 %elem_size)
  %new_len = sub i32 %len, 1
  %tail = sub i32 %new_len, %idx
  %has_tail = icmp sgt i32 %tail, 0
  br i1 %has_tail, label %shift, label %finish
shift:
  %dst_off = mul i32 %idx, %elem_size
  %src_idx = add i32 %idx, 1
  %src_off = mul i32 %src_idx, %elem_size
  %cbytes = mul i32 %tail, %elem_size
  %dst_p = getelementptr inbounds i8, ptr %data, i32 %dst_off
  %src_p = getelementptr inbounds i8, ptr %data, i32 %src_off
  call void @vy_memcpy(ptr %dst_p, ptr %src_p, i32 %cbytes)
  br label %finish
finish:
  store i32 %new_len, ptr %lp
  ret i64 %val
}}
"#,
        f_ptr = f_ptr,
        f_len = f_len,
        oom_ptr = oom_ptr,
        oom_len = oom_len,
        oob_ptr = oob_ptr,
        oob_len = oob_len,
        empty_pop_ptr = empty_pop_ptr,
        empty_pop_len = empty_pop_len
    );
}

/// Emit `list.reverse` / `list.contains` helpers. Must be emitted after
/// `emit_list_helpers` (uses `vy_list_read_slot` / `vy_list_write_slot`) and,
/// for `list_contains`, after the string helpers with `str_eq` enabled
/// (uses `vy_str_eq`). Element kinds follow `elem_kind` in codegen:
/// 0=I32, 1=F64, 2=String, 3=Bool, 4=I64, 5=F32, >=100 nested list
/// (inner kind = kind - 100). Equality is deep for strings and nested
/// lists; floats compare with `fcmp oeq` (NaN never matches, -0.0 == 0.0).
pub fn emit_list_reverse_contains_helpers(ir: &mut String, needs: RuntimeNeeds) {
    if needs.list_reverse {
        let _ = writeln!(
            ir,
            r#"define internal void @vy_list_reverse(ptr %l, i32 %elem_size) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  %half = udiv i32 %len, 2
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %step ]
  %done = icmp eq i32 %i, %half
  br i1 %done, label %exit, label %step
step:
  %j0 = sub i32 %len, 1
  %j = sub i32 %j0, %i
  %a = call i64 @vy_list_read_slot(ptr %data, i32 %i, i32 %elem_size)
  %b = call i64 @vy_list_read_slot(ptr %data, i32 %j, i32 %elem_size)
  call void @vy_list_write_slot(ptr %data, i32 %i, i32 %elem_size, i64 %b)
  call void @vy_list_write_slot(ptr %data, i32 %j, i32 %elem_size, i64 %a)
  %next = add i32 %i, 1
  br label %loop
exit:
  ret void
}}
"#
        );
    }

    if needs.list_contains {
        let _ = writeln!(
            ir,
            r#"define internal i32 @vy_elem_size_for_kind(i32 %kind) nounwind {{
entry:
  %is8a = icmp eq i32 %kind, 1
  %is8b = icmp eq i32 %kind, 4
  %is8 = or i1 %is8a, %is8b
  br i1 %is8, label %ret8, label %chk1
ret8:
  ret i32 8
chk1:
  %is1 = icmp eq i32 %kind, 3
  br i1 %is1, label %ret1, label %ret4
ret1:
  ret i32 1
ret4:
  ret i32 4
}}

define internal i1 @vy_elem_eq(i64 %a, i64 %b, i32 %kind) nounwind {{
entry:
  %is_str = icmp eq i32 %kind, 2
  br i1 %is_str, label %cmp_str, label %chk_list
cmp_str:
  %ai = trunc i64 %a to i32
  %ap = inttoptr i32 %ai to ptr
  %bi = trunc i64 %b to i32
  %bp = inttoptr i32 %bi to ptr
  %seq = call i1 @vy_str_eq(ptr %ap, ptr %bp)
  ret i1 %seq
chk_list:
  %is_list = icmp sge i32 %kind, 100
  br i1 %is_list, label %cmp_list, label %chk_f64
cmp_list:
  %ali = trunc i64 %a to i32
  %alp = inttoptr i32 %ali to ptr
  %bli = trunc i64 %b to i32
  %blp = inttoptr i32 %bli to ptr
  %inner = sub i32 %kind, 100
  %leq = call i1 @vy_list_eq(ptr %alp, ptr %blp, i32 %inner)
  ret i1 %leq
chk_f64:
  %is_f64 = icmp eq i32 %kind, 1
  br i1 %is_f64, label %cmp_f64, label %chk_f32
cmp_f64:
  %af = bitcast i64 %a to double
  %bf = bitcast i64 %b to double
  %feq = fcmp oeq double %af, %bf
  ret i1 %feq
chk_f32:
  %is_f32 = icmp eq i32 %kind, 5
  br i1 %is_f32, label %cmp_f32, label %cmp_int
cmp_f32:
  %ai32 = trunc i64 %a to i32
  %af32 = bitcast i32 %ai32 to float
  %bi32 = trunc i64 %b to i32
  %bf32 = bitcast i32 %bi32 to float
  %f32eq = fcmp oeq float %af32, %bf32
  ret i1 %f32eq
cmp_int:
  %ieq = icmp eq i64 %a, %b
  ret i1 %ieq
}}

define internal i1 @vy_list_eq(ptr %a, ptr %b, i32 %kind) nounwind {{
entry:
  br label %chk_len
chk_len:
  %alp = getelementptr inbounds i8, ptr %a, i32 4
  %alen = load i32, ptr %alp
  %blp = getelementptr inbounds i8, ptr %b, i32 4
  %blen = load i32, ptr %blp
  %len_eq = icmp eq i32 %alen, %blen
  br i1 %len_eq, label %prep, label %ret_false
prep:
  %adp = getelementptr inbounds i8, ptr %a, i32 12
  %adata = load ptr, ptr %adp
  %bdp = getelementptr inbounds i8, ptr %b, i32 12
  %bdata = load ptr, ptr %bdp
  %es = call i32 @vy_elem_size_for_kind(i32 %kind)
  br label %loop
loop:
  %i = phi i32 [ 0, %prep ], [ %next, %step ]
  %done = icmp eq i32 %i, %alen
  br i1 %done, label %ret_true, label %cmp_elem
cmp_elem:
  %av = call i64 @vy_list_read_slot(ptr %adata, i32 %i, i32 %es)
  %bv = call i64 @vy_list_read_slot(ptr %bdata, i32 %i, i32 %es)
  %eq = call i1 @vy_elem_eq(i64 %av, i64 %bv, i32 %kind)
  br i1 %eq, label %step, label %ret_false
step:
  %next = add i32 %i, 1
  br label %loop
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}

define internal i1 @vy_list_contains(ptr %l, i64 %val, i32 %elem_size, i32 %kind) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %l, i32 4
  %len = load i32, ptr %lp
  %dp = getelementptr inbounds i8, ptr %l, i32 12
  %data = load ptr, ptr %dp
  br label %loop
loop:
  %i = phi i32 [ 0, %entry ], [ %next, %step ]
  %done = icmp eq i32 %i, %len
  br i1 %done, label %ret_false, label %cmp_elem
cmp_elem:
  %ev = call i64 @vy_list_read_slot(ptr %data, i32 %i, i32 %elem_size)
  %eq = call i1 @vy_elem_eq(i64 %ev, i64 %val, i32 %kind)
  br i1 %eq, label %ret_true, label %step
step:
  %next = add i32 %i, 1
  br label %loop
ret_true:
  ret i1 1
ret_false:
  ret i1 0
}}
"#
        );
    }
}

/// Heap retain/release by encoded element kind (see `elem_kind` in
/// codegen): kind 2 = String, kind >= 100 = nested list with inner
/// element kind `kind - 100`. Emitted with the list helpers so map
/// helpers (emitted afterwards) can call them.
pub fn emit_heap_kind_helpers(ir: &mut String) {
    let _ = writeln!(
        ir,
        r#"define internal i32 @vy_kind_to_desc(i32 %kind) nounwind {{
entry:
  %is_str = icmp eq i32 %kind, 2
  br i1 %is_str, label %ret_str, label %chk_list
ret_str:
  ret i32 1
chk_list:
  %is_list = icmp sge i32 %kind, 100
  br i1 %is_list, label %list_desc, label %ret_scalar
ret_scalar:
  ret i32 0
list_desc:
  %inner = sub i32 %kind, 100
  %inner_desc = call i32 @vy_kind_to_desc(i32 %inner)
  %desc = add i32 %inner_desc, 2
  ret i32 %desc
}}

define internal void @vy_heap_retain_kind(ptr %p, i32 %kind) nounwind {{
entry:
  %is_str = icmp eq i32 %kind, 2
  br i1 %is_str, label %ret_str, label %chk_list
ret_str:
  %unused_s = call ptr @vy_str_retain(ptr %p)
  ret void
chk_list:
  %is_list = icmp sge i32 %kind, 100
  br i1 %is_list, label %ret_list, label %done
ret_list:
  %unused_l = call ptr @vy_list_retain(ptr %p)
  ret void
done:
  ret void
}}

define internal void @vy_heap_release_kind(ptr %p, i32 %kind) nounwind {{
entry:
  %is_str = icmp eq i32 %kind, 2
  br i1 %is_str, label %rel_str, label %chk_list
rel_str:
  call void @vy_str_release(ptr %p)
  ret void
chk_list:
  %is_list = icmp sge i32 %kind, 100
  br i1 %is_list, label %rel_list, label %done
rel_list:
  %inner = sub i32 %kind, 100
  %desc = call i32 @vy_kind_to_desc(i32 %inner)
  call void @vy_list_release(ptr %p, i32 %desc)
  ret void
done:
  ret void
}}
"#
    );
}

/// Emit open-addressed linear-probing Map helpers (`%VeyxonWasmMap = { i32 rc, i32 len, i32 cap, i32 tombstones, ptr buckets }`).
/// Bucket layout (24 bytes): `[+0] i8 state (0=empty, 1=occupied, 2=tombstone), [+8] i64 key, [+16] i64 val`.
/// `key_kind`: 0=I32, 1=String, 2=Bool, 3=I64. `val_kind`: 0=I32, 1=F64, 2=String, 3=Bool,
/// 4=I64, 5=F32, >=100 nested list (inner kind = val_kind - 100).
pub fn emit_map_helpers(
    ir: &mut String,
    f_ptr: &str,
    f_len: usize,
    oom_ptr: &str,
    oom_len: usize,
    miss_ptr: &str,
    miss_len: usize,
) {
    let _ = writeln!(
        ir,
        r#"define internal i32 @vy_hash_key(i64 %key, i32 %key_kind) nounwind {{
entry:
  %is_str = icmp eq i32 %key_kind, 1
  br i1 %is_str, label %hash_str, label %chk_bool
chk_bool:
  %is_bool = icmp eq i32 %key_kind, 2
  br i1 %is_bool, label %hash_bool, label %chk_i64
chk_i64:
  %is_i64 = icmp eq i32 %key_kind, 3
  br i1 %is_i64, label %hash_i64, label %hash_i32
hash_i64:
  %hi = lshr i64 %key, 32
  %fold = xor i64 %key, %hi
  %x0_64 = trunc i64 %fold to i32
  %s1_64 = lshr i32 %x0_64, 16
  %x1_64 = xor i32 %x0_64, %s1_64
  %x2_64 = mul i32 %x1_64, 73244475
  %s2_64 = lshr i32 %x2_64, 16
  %x3_64 = xor i32 %x2_64, %s2_64
  ret i32 %x3_64
hash_bool:
  %bk = trunc i64 %key to i32
  %b1 = and i32 %bk, 1
  ret i32 %b1
hash_i32:
  %x0 = trunc i64 %key to i32
  %s1 = lshr i32 %x0, 16
  %x1 = xor i32 %x0, %s1
  %x2 = mul i32 %x1, 73244475
  %s2 = lshr i32 %x2, 16
  %x3 = xor i32 %x2, %s2
  %x4 = mul i32 %x3, 73244475
  %s3 = lshr i32 %x4, 16
  %x5 = xor i32 %x4, %s3
  ret i32 %x5
hash_str:
  %sp_i = trunc i64 %key to i32
  %sp = inttoptr i32 %sp_i to ptr
  %lp = getelementptr inbounds i8, ptr %sp, i32 4
  %len = load i32, ptr %lp
  %dp = getelementptr inbounds i8, ptr %sp, i32 8
  br label %loop
loop:
  %i = phi i32 [ 0, %hash_str ], [ %next, %step ]
  %h = phi i32 [ -2128831035, %hash_str ], [ %h2, %step ]
  %done = icmp eq i32 %i, %len
  br i1 %done, label %exit, label %step
step:
  %bp = getelementptr inbounds i8, ptr %dp, i32 %i
  %b = load i8, ptr %bp
  %bz = zext i8 %b to i32
  %h1 = xor i32 %h, %bz
  %h2 = mul i32 %h1, 16777619
  %next = add i32 %i, 1
  br label %loop
exit:
  ret i32 %h
}}

define internal i1 @vy_key_eq(i64 %a, i64 %b, i32 %key_kind) nounwind {{
entry:
  %is_str = icmp eq i32 %key_kind, 1
  br i1 %is_str, label %cmp_str, label %cmp_int
cmp_int:
  %eq = icmp eq i64 %a, %b
  ret i1 %eq
cmp_str:
  %ai = trunc i64 %a to i32
  %bi = trunc i64 %b to i32
  %ap = inttoptr i32 %ai to ptr
  %bp = inttoptr i32 %bi to ptr
  %seq = call i1 @vy_str_eq(ptr %ap, ptr %bp)
  ret i1 %seq
}}

define internal i32 @vy_key_cmp(i64 %a, i64 %b, i32 %key_kind) nounwind {{
entry:
  %is_str = icmp eq i32 %key_kind, 1
  br i1 %is_str, label %cmp_str, label %chk_bool
chk_bool:
  %is_bool = icmp eq i32 %key_kind, 2
  br i1 %is_bool, label %cmp_bool, label %chk_i64
chk_i64:
  %is_i64 = icmp eq i32 %key_kind, 3
  br i1 %is_i64, label %cmp_i64, label %cmp_i32
cmp_i64:
  %slt64 = icmp slt i64 %a, %b
  br i1 %slt64, label %lt, label %chk_sgt64
chk_sgt64:
  %sgt64 = icmp sgt i64 %a, %b
  br i1 %sgt64, label %gt, label %eq
cmp_i32:
  %ai = trunc i64 %a to i32
  %bi = trunc i64 %b to i32
  %slt = icmp slt i32 %ai, %bi
  br i1 %slt, label %lt, label %chk_sgt
chk_sgt:
  %sgt = icmp sgt i32 %ai, %bi
  br i1 %sgt, label %gt, label %eq
cmp_bool:
  %ab = trunc i64 %a to i32
  %bb = trunc i64 %b to i32
  %ult = icmp ult i32 %ab, %bb
  br i1 %ult, label %lt, label %chk_ugt
chk_ugt:
  %ugt = icmp ugt i32 %ab, %bb
  br i1 %ugt, label %gt, label %eq
cmp_str:
  %asi = trunc i64 %a to i32
  %bsi = trunc i64 %b to i32
  %ap = inttoptr i32 %asi to ptr
  %bp = inttoptr i32 %bsi to ptr
  %sc = call i32 @vy_str_cmp(ptr %ap, ptr %bp)
  ret i32 %sc
lt:
  ret i32 -1
eq:
  ret i32 0
gt:
  ret i32 1
}}

define internal ptr @vy_map_new() nounwind {{
entry:
  %m = call ptr @vy_alloc(i32 20)
  store i32 1, ptr %m
  %lp = getelementptr inbounds i8, ptr %m, i32 4
  store i32 0, ptr %lp
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  store i32 0, ptr %cp
  %tp = getelementptr inbounds i8, ptr %m, i32 12
  store i32 0, ptr %tp
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  store ptr null, ptr %bp
  ret ptr %m
}}

define internal ptr @vy_map_retain(ptr %m) nounwind {{
entry:
  %is_null = icmp eq ptr %m, null
  br i1 %is_null, label %done, label %inc
inc:
  %rc = load i32, ptr %m
  %rc1 = add i32 %rc, 1
  store i32 %rc1, ptr %m
  br label %done
done:
  ret ptr %m
}}

define internal void @vy_map_release(ptr %m, i32 %key_kind, i32 %val_kind) nounwind {{
entry:
  %is_null = icmp eq ptr %m, null
  br i1 %is_null, label %done, label %dec
dec:
  %rc = load i32, ptr %m
  %rc1 = sub i32 %rc, 1
  %drop = icmp eq i32 %rc1, 0
  br i1 %drop, label %free_entries_chk, label %store_rc
store_rc:
  store i32 %rc1, ptr %m
  br label %done
free_entries_chk:
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  %cap = load i32, ptr %cp
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %buckets = load ptr, ptr %bp
  %k_str = icmp eq i32 %key_kind, 1
  %v_str_eq = icmp eq i32 %val_kind, 2
  %v_list = icmp sge i32 %val_kind, 100
  %v_str = or i1 %v_str_eq, %v_list
  %any_str = or i1 %k_str, %v_str
  %need_loop = and i1 %any_str, true
  %has_cap = icmp sgt i32 %cap, 0
  %do_drop = and i1 %need_loop, %has_cap
  br i1 %do_drop, label %loop, label %free_buf
loop:
  %i = phi i32 [ 0, %free_entries_chk ], [ %next, %next_it ]
  %end = icmp eq i32 %i, %cap
  br i1 %end, label %free_buf, label %chk_occ
chk_occ:
  %off = mul i32 %i, 24
  %bkt = getelementptr inbounds i8, ptr %buckets, i32 %off
  %st = load i8, ptr %bkt
  %occ = icmp eq i8 %st, 1
  br i1 %occ, label %drop_k, label %next_it
drop_k:
  br i1 %k_str, label %rel_k, label %drop_v
rel_k:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %kv = load i64, ptr %kp
  %ki = trunc i64 %kv to i32
  %ksp = inttoptr i32 %ki to ptr
  call void @vy_str_release(ptr %ksp)
  br label %drop_v
drop_v:
  br i1 %v_str, label %rel_v, label %next_it
rel_v:
  %vp = getelementptr inbounds i8, ptr %bkt, i32 16
  %vv = load i64, ptr %vp
  %vi = trunc i64 %vv to i32
  %vsp = inttoptr i32 %vi to ptr
  call void @vy_heap_release_kind(ptr %vsp, i32 %val_kind)
  br label %next_it
next_it:
  %next = add i32 %i, 1
  br label %loop
free_buf:
  call void @vy_free(ptr %buckets)
  call void @vy_free(ptr %m)
  br label %done
done:
  ret void
}}

define internal void @vy_map_rehash(ptr %m, i32 %new_cap, i32 %key_kind) nounwind {{
entry:
  %bytes_m = call {{ i32, i1 }} @llvm.umul.with.overflow.i32(i32 %new_cap, i32 24)
  %bytes = extractvalue {{ i32, i1 }} %bytes_m, 0
  %ovf = extractvalue {{ i32, i1 }} %bytes_m, 1
  br i1 %ovf, label %oom, label %alloc_bkts
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
alloc_bkts:
  %nbkts = call ptr @vy_alloc(i32 %bytes)
  call void @vy_zero(ptr %nbkts, i32 %bytes)
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  %ocap = load i32, ptr %cp
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %obkts = load ptr, ptr %bp
  %mask = sub i32 %new_cap, 1
  br label %loop
loop:
  %i = phi i32 [ 0, %alloc_bkts ], [ %next, %next_it ]
  %end = icmp eq i32 %i, %ocap
  br i1 %end, label %finish, label %chk_occ
chk_occ:
  %off = mul i32 %i, 24
  %obkt = getelementptr inbounds i8, ptr %obkts, i32 %off
  %st = load i8, ptr %obkt
  %occ = icmp eq i8 %st, 1
  br i1 %occ, label %reins, label %next_it
reins:
  %okp = getelementptr inbounds i8, ptr %obkt, i32 8
  %ovp = getelementptr inbounds i8, ptr %obkt, i32 16
  %key = load i64, ptr %okp
  %val = load i64, ptr %ovp
  %h = call i32 @vy_hash_key(i64 %key, i32 %key_kind)
  %idx0 = and i32 %h, %mask
  br label %probe
probe:
  %pidx = phi i32 [ %idx0, %reins ], [ %pnext, %probe_next ]
  %poff = mul i32 %pidx, 24
  %nbkt = getelementptr inbounds i8, ptr %nbkts, i32 %poff
  %nst = load i8, ptr %nbkt
  %is_emp = icmp eq i8 %nst, 0
  br i1 %is_emp, label %place, label %probe_next
probe_next:
  %p1 = add i32 %pidx, 1
  %pnext = and i32 %p1, %mask
  br label %probe
place:
  store i8 1, ptr %nbkt
  %nkp = getelementptr inbounds i8, ptr %nbkt, i32 8
  %nvp = getelementptr inbounds i8, ptr %nbkt, i32 16
  store i64 %key, ptr %nkp
  store i64 %val, ptr %nvp
  br label %next_it
next_it:
  %next = add i32 %i, 1
  br label %loop
finish:
  call void @vy_free(ptr %obkts)
  store i32 %new_cap, ptr %cp
  %tp = getelementptr inbounds i8, ptr %m, i32 12
  store i32 0, ptr %tp
  store ptr %nbkts, ptr %bp
  ret void
}}

define internal ptr @vy_map_ensure_unique(ptr %m, i32 %key_kind, i32 %val_kind) nounwind {{
entry:
  %rc = load i32, ptr %m
  %uniq = icmp eq i32 %rc, 1
  br i1 %uniq, label %ret_same, label %clone
ret_same:
  ret ptr %m
clone:
  %rc1 = sub i32 %rc, 1
  store i32 %rc1, ptr %m
  %nm = call ptr @vy_map_new()
  %olp = getelementptr inbounds i8, ptr %m, i32 4
  %ocp = getelementptr inbounds i8, ptr %m, i32 8
  %obpp = getelementptr inbounds i8, ptr %m, i32 16
  %olen = load i32, ptr %olp
  %ocap = load i32, ptr %ocp
  %obkts = load ptr, ptr %obpp
  %has = icmp sgt i32 %ocap, 0
  br i1 %has, label %alloc_bkts, label %done
alloc_bkts:
  %bytes = mul i32 %ocap, 24
  %nbkts = call ptr @vy_alloc(i32 %bytes)
  call void @vy_memcpy(ptr %nbkts, ptr %obkts, i32 %bytes)
  %nlp = getelementptr inbounds i8, ptr %nm, i32 4
  %ncp = getelementptr inbounds i8, ptr %nm, i32 8
  %ntp = getelementptr inbounds i8, ptr %nm, i32 12
  %nbpp = getelementptr inbounds i8, ptr %nm, i32 16
  %otp = getelementptr inbounds i8, ptr %m, i32 12
  %otomb = load i32, ptr %otp
  store i32 %olen, ptr %nlp
  store i32 %ocap, ptr %ncp
  store i32 %otomb, ptr %ntp
  store ptr %nbkts, ptr %nbpp
  %k_str = icmp eq i32 %key_kind, 1
  %v_str_eq = icmp eq i32 %val_kind, 2
  %v_list = icmp sge i32 %val_kind, 100
  %v_str = or i1 %v_str_eq, %v_list
  %any_str = or i1 %k_str, %v_str
  br i1 %any_str, label %loop, label %done
loop:
  %i = phi i32 [ 0, %alloc_bkts ], [ %next, %next_it ]
  %end = icmp eq i32 %i, %ocap
  br i1 %end, label %done, label %chk_occ
chk_occ:
  %off = mul i32 %i, 24
  %bkt = getelementptr inbounds i8, ptr %nbkts, i32 %off
  %st = load i8, ptr %bkt
  %occ = icmp eq i8 %st, 1
  br i1 %occ, label %ret_k, label %next_it
ret_k:
  br i1 %k_str, label %do_rk, label %ret_v
do_rk:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %kv = load i64, ptr %kp
  %ki = trunc i64 %kv to i32
  %ksp = inttoptr i32 %ki to ptr
  %unusedk = call ptr @vy_str_retain(ptr %ksp)
  br label %ret_v
ret_v:
  br i1 %v_str, label %do_rv, label %next_it
do_rv:
  %vp = getelementptr inbounds i8, ptr %bkt, i32 16
  %vv = load i64, ptr %vp
  %vi = trunc i64 %vv to i32
  %vsp = inttoptr i32 %vi to ptr
  call void @vy_heap_retain_kind(ptr %vsp, i32 %val_kind)
  br label %next_it
next_it:
  %next = add i32 %i, 1
  br label %loop
done:
  ret ptr %nm
}}

define internal void @vy_map_set(ptr %m, i64 %key, i64 %val, i32 %key_kind, i32 %val_kind) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %m, i32 4
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  %tp = getelementptr inbounds i8, ptr %m, i32 12
  %len = load i32, ptr %lp
  %cap0 = load i32, ptr %cp
  %tomb = load i32, ptr %tp
  %is_z = icmp eq i32 %cap0, 0
  br i1 %is_z, label %init_cap, label %chk_existing
chk_existing:
  %ex_idx = call i32 @vy_map_find_bucket(ptr %m, i64 %key, i32 %key_kind)
  %ex_hit = icmp ne i32 %ex_idx, -1
  br i1 %ex_hit, label %hit_existing, label %chk_load
hit_existing:
  %bp_ex = getelementptr inbounds i8, ptr %m, i32 16
  %bkts_ex = load ptr, ptr %bp_ex
  %off_ex = mul i32 %ex_idx, 24
  %bkt_ex = getelementptr inbounds i8, ptr %bkts_ex, i32 %off_ex
  %vp_ex0 = getelementptr inbounds i8, ptr %bkt_ex, i32 16
  %v_str_ex0_eq = icmp eq i32 %val_kind, 2
  %v_list_ex0 = icmp sge i32 %val_kind, 100
  %v_str_ex0 = or i1 %v_str_ex0_eq, %v_list_ex0
  br i1 %v_str_ex0, label %rc_upd0, label %write_ex0
rc_upd0:
  %nv_i0 = trunc i64 %val to i32
  %nv_p0 = inttoptr i32 %nv_i0 to ptr
  call void @vy_heap_retain_kind(ptr %nv_p0, i32 %val_kind)
  %ov_v0 = load i64, ptr %vp_ex0
  %ov_i0 = trunc i64 %ov_v0 to i32
  %ov_p0 = inttoptr i32 %ov_i0 to ptr
  call void @vy_heap_release_kind(ptr %ov_p0, i32 %val_kind)
  br label %write_ex0
write_ex0:
  store i64 %val, ptr %vp_ex0
  ret void
init_cap:
  call void @vy_map_rehash(ptr %m, i32 8, i32 %key_kind)
  br label %ready
chk_load:
  %used = add i32 %len, %tomb
  %used1 = add i32 %used, 1
  %lhs = mul i32 %used1, 4
  %rhs = mul i32 %cap0, 3
  %full = icmp sge i32 %lhs, %rhs
  br i1 %full, label %chk_live_fit, label %ready
chk_live_fit:
  %live1 = add i32 %len, 1
  %live_lhs = mul i32 %live1, 4
  %fits_cur = icmp slt i32 %live_lhs, %rhs
  br i1 %fits_cur, label %rehash_same, label %grow
rehash_same:
  call void @vy_map_rehash(ptr %m, i32 %cap0, i32 %key_kind)
  br label %ready
grow:
  %nc = call {{ i32, i1 }} @llvm.uadd.with.overflow.i32(i32 %cap0, i32 %cap0)
  %nc_val = extractvalue {{ i32, i1 }} %nc, 0
  %nc_ovf = extractvalue {{ i32, i1 }} %nc, 1
  br i1 %nc_ovf, label %oom, label %do_grow
oom:
  call void @veyxon_host_trap(i32 5, {f_ptr}, i32 {f_len}, i32 1, i32 1, {oom_ptr}, i32 {oom_len})
  unreachable
do_grow:
  call void @vy_map_rehash(ptr %m, i32 %nc_val, i32 %key_kind)
  br label %ready
ready:
  %cap = load i32, ptr %cp
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %bkts = load ptr, ptr %bp
  %mask = sub i32 %cap, 1
  %h = call i32 @vy_hash_key(i64 %key, i32 %key_kind)
  %idx0 = and i32 %h, %mask
  br label %probe
probe:
  %pidx = phi i32 [ %idx0, %ready ], [ %pnext, %probe_next ]
  %first_tomb = phi i32 [ -1, %ready ], [ %ft_next, %probe_next ]
  %poff = mul i32 %pidx, 24
  %bkt = getelementptr inbounds i8, ptr %bkts, i32 %poff
  %st = load i8, ptr %bkt
  %is_emp = icmp eq i8 %st, 0
  br i1 %is_emp, label %insert_new, label %chk_occ
chk_occ:
  %is_occ = icmp eq i8 %st, 1
  br i1 %is_occ, label %cmp_k, label %note_tomb
note_tomb:
  %no_tomb = icmp eq i32 %first_tomb, -1
  %ft_tomb = select i1 %no_tomb, i32 %pidx, i32 %first_tomb
  br label %probe_next_t
cmp_k:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %ckey = load i64, ptr %kp
  %keq = call i1 @vy_key_eq(i64 %ckey, i64 %key, i32 %key_kind)
  br i1 %keq, label %update_existing, label %probe_next_k
probe_next_k:
  br label %probe_next
probe_next_t:
  br label %probe_next
probe_next:
  %ft_next = phi i32 [ %first_tomb, %probe_next_k ], [ %ft_tomb, %probe_next_t ]
  %p1 = add i32 %pidx, 1
  %pnext = and i32 %p1, %mask
  br label %probe
update_existing:
  %vp_ex = getelementptr inbounds i8, ptr %bkt, i32 16
  %v_str_ex_eq = icmp eq i32 %val_kind, 2
  %v_list_ex = icmp sge i32 %val_kind, 100
  %v_str_ex = or i1 %v_str_ex_eq, %v_list_ex
  br i1 %v_str_ex, label %rc_upd, label %write_ex
rc_upd:
  %nv_i = trunc i64 %val to i32
  %nv_p = inttoptr i32 %nv_i to ptr
  call void @vy_heap_retain_kind(ptr %nv_p, i32 %val_kind)
  %ov_v = load i64, ptr %vp_ex
  %ov_i = trunc i64 %ov_v to i32
  %ov_p = inttoptr i32 %ov_i to ptr
  call void @vy_heap_release_kind(ptr %ov_p, i32 %val_kind)
  br label %write_ex
write_ex:
  store i64 %val, ptr %vp_ex
  ret void
insert_new:
  %use_tomb = icmp ne i32 %first_tomb, -1
  %ins_idx = select i1 %use_tomb, i32 %first_tomb, i32 %pidx
  br i1 %use_tomb, label %dec_tomb, label %do_ins
dec_tomb:
  %t0 = load i32, ptr %tp
  %t1 = sub i32 %t0, 1
  store i32 %t1, ptr %tp
  br label %do_ins
do_ins:
  %ioff = mul i32 %ins_idx, 24
  %ibkt = getelementptr inbounds i8, ptr %bkts, i32 %ioff
  store i8 1, ptr %ibkt
  %ikp = getelementptr inbounds i8, ptr %ibkt, i32 8
  %ivp = getelementptr inbounds i8, ptr %ibkt, i32 16
  %k_str_in = icmp eq i32 %key_kind, 1
  br i1 %k_str_in, label %rk_in, label %sk_in
rk_in:
  %ki_in = trunc i64 %key to i32
  %kp_in = inttoptr i32 %ki_in to ptr
  %unused_ki = call ptr @vy_str_retain(ptr %kp_in)
  br label %sk_in
sk_in:
  store i64 %key, ptr %ikp
  %v_str_in_eq = icmp eq i32 %val_kind, 2
  %v_list_in = icmp sge i32 %val_kind, 100
  %v_str_in = or i1 %v_str_in_eq, %v_list_in
  br i1 %v_str_in, label %rv_in, label %sv_in
rv_in:
  %vi_in = trunc i64 %val to i32
  %vp_in = inttoptr i32 %vi_in to ptr
  call void @vy_heap_retain_kind(ptr %vp_in, i32 %val_kind)
  br label %sv_in
sv_in:
  store i64 %val, ptr %ivp
  %len1 = add i32 %len, 1
  store i32 %len1, ptr %lp
  ret void
}}

define internal i32 @vy_map_find_bucket(ptr %m, i64 %key, i32 %key_kind) nounwind {{
entry:
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  %cap = load i32, ptr %cp
  %empty = icmp eq i32 %cap, 0
  br i1 %empty, label %not_found, label %prep
prep:
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %bkts = load ptr, ptr %bp
  %mask = sub i32 %cap, 1
  %h = call i32 @vy_hash_key(i64 %key, i32 %key_kind)
  %idx0 = and i32 %h, %mask
  br label %probe
probe:
  %pidx = phi i32 [ %idx0, %prep ], [ %pnext, %probe_next ]
  %poff = mul i32 %pidx, 24
  %bkt = getelementptr inbounds i8, ptr %bkts, i32 %poff
  %st = load i8, ptr %bkt
  %is_emp = icmp eq i8 %st, 0
  br i1 %is_emp, label %not_found, label %chk_occ
chk_occ:
  %is_occ = icmp eq i8 %st, 1
  br i1 %is_occ, label %cmp_k, label %probe_next
cmp_k:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %ckey = load i64, ptr %kp
  %keq = call i1 @vy_key_eq(i64 %ckey, i64 %key, i32 %key_kind)
  br i1 %keq, label %found, label %probe_next
probe_next:
  %p1 = add i32 %pidx, 1
  %pnext = and i32 %p1, %mask
  br label %probe
found:
  ret i32 %pidx
not_found:
  ret i32 -1
}}

define internal i64 @vy_map_get(ptr %m, i64 %key, i32 %key_kind, i32 %val_kind, ptr %file, i32 %flen, i32 %line, i32 %col) nounwind {{
entry:
  %idx = call i32 @vy_map_find_bucket(ptr %m, i64 %key, i32 %key_kind)
  %miss = icmp eq i32 %idx, -1
  br i1 %miss, label %trap_miss, label %hit
trap_miss:
  call void @veyxon_host_trap(i32 16, ptr %file, i32 %flen, i32 %line, i32 %col, {miss_ptr}, i32 {miss_len})
  unreachable
hit:
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %bkts = load ptr, ptr %bp
  %off = mul i32 %idx, 24
  %bkt = getelementptr inbounds i8, ptr %bkts, i32 %off
  %vp = getelementptr inbounds i8, ptr %bkt, i32 16
  %val = load i64, ptr %vp
  %v_str_eq = icmp eq i32 %val_kind, 2
  %v_list = icmp sge i32 %val_kind, 100
  %v_str = or i1 %v_str_eq, %v_list
  br i1 %v_str, label %ret_s, label %done
ret_s:
  %vi = trunc i64 %val to i32
  %vsp = inttoptr i32 %vi to ptr
  call void @vy_heap_retain_kind(ptr %vsp, i32 %val_kind)
  br label %done
done:
  ret i64 %val
}}

define internal i1 @vy_map_contains(ptr %m, i64 %key, i32 %key_kind) nounwind {{
entry:
  %idx = call i32 @vy_map_find_bucket(ptr %m, i64 %key, i32 %key_kind)
  %found = icmp ne i32 %idx, -1
  ret i1 %found
}}

define internal i1 @vy_map_remove(ptr %m, i64 %key, i32 %key_kind, i32 %val_kind) nounwind {{
entry:
  %idx = call i32 @vy_map_find_bucket(ptr %m, i64 %key, i32 %key_kind)
  %miss = icmp eq i32 %idx, -1
  br i1 %miss, label %ret_false, label %hit
ret_false:
  ret i1 0
hit:
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %bkts = load ptr, ptr %bp
  %off = mul i32 %idx, 24
  %bkt = getelementptr inbounds i8, ptr %bkts, i32 %off
  store i8 2, ptr %bkt
  %k_str = icmp eq i32 %key_kind, 1
  br i1 %k_str, label %rel_k, label %chk_v
rel_k:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %kv = load i64, ptr %kp
  %ki = trunc i64 %kv to i32
  %ksp = inttoptr i32 %ki to ptr
  call void @vy_str_release(ptr %ksp)
  br label %chk_v
chk_v:
  %v_str_eq = icmp eq i32 %val_kind, 2
  %v_list = icmp sge i32 %val_kind, 100
  %v_str = or i1 %v_str_eq, %v_list
  br i1 %v_str, label %rel_v, label %upd_cnt
rel_v:
  %vp = getelementptr inbounds i8, ptr %bkt, i32 16
  %vv = load i64, ptr %vp
  %vi = trunc i64 %vv to i32
  %vsp = inttoptr i32 %vi to ptr
  call void @vy_heap_release_kind(ptr %vsp, i32 %val_kind)
  br label %upd_cnt
upd_cnt:
  %lp = getelementptr inbounds i8, ptr %m, i32 4
  %len = load i32, ptr %lp
  %len1 = sub i32 %len, 1
  store i32 %len1, ptr %lp
  %tp = getelementptr inbounds i8, ptr %m, i32 12
  %tomb = load i32, ptr %tp
  %tomb1 = add i32 %tomb, 1
  store i32 %tomb1, ptr %tp
  ret i1 1
}}

define internal ptr @vy_map_collect_sorted(ptr %m, i32 %key_kind, i32 %val_kind, i32 %want_vals, i32 %out_elem_size) nounwind {{
entry:
  %lp = getelementptr inbounds i8, ptr %m, i32 4
  %len = load i32, ptr %lp
  %out = call ptr @vy_list_new(i32 %len, i32 %out_elem_size)
  %has = icmp sgt i32 %len, 0
  br i1 %has, label %prep, label %done
prep:
  %pair_bytes = mul i32 %len, 16
  %pairs = call ptr @vy_alloc(i32 %pair_bytes)
  %cp = getelementptr inbounds i8, ptr %m, i32 8
  %cap = load i32, ptr %cp
  %bp = getelementptr inbounds i8, ptr %m, i32 16
  %bkts = load ptr, ptr %bp
  br label %gather
gather:
  %i = phi i32 [ 0, %prep ], [ %i_next, %gather_next ]
  %cnt = phi i32 [ 0, %prep ], [ %cnt_next, %gather_next ]
  %gend = icmp eq i32 %i, %cap
  br i1 %gend, label %sort_outer, label %gather_chk
gather_chk:
  %boff = mul i32 %i, 24
  %bkt = getelementptr inbounds i8, ptr %bkts, i32 %boff
  %st = load i8, ptr %bkt
  %occ = icmp eq i8 %st, 1
  br i1 %occ, label %gather_add, label %gather_skip
gather_add:
  %kp = getelementptr inbounds i8, ptr %bkt, i32 8
  %vp = getelementptr inbounds i8, ptr %bkt, i32 16
  %kval = load i64, ptr %kp
  %vval = load i64, ptr %vp
  %poff = mul i32 %cnt, 16
  %pkp = getelementptr inbounds i8, ptr %pairs, i32 %poff
  %pvp = getelementptr inbounds i8, ptr %pkp, i32 8
  store i64 %kval, ptr %pkp
  store i64 %vval, ptr %pvp
  %cnt_inc = add i32 %cnt, 1
  br label %gather_next
gather_skip:
  br label %gather_next
gather_next:
  %cnt_next = phi i32 [ %cnt_inc, %gather_add ], [ %cnt, %gather_skip ]
  %i_next = add i32 %i, 1
  br label %gather
sort_outer:
  %si = phi i32 [ 1, %gather ], [ %si_next, %sort_ins ]
  %sdone = icmp sge i32 %si, %len
  br i1 %sdone, label %emit_prep, label %sort_pick
sort_pick:
  %soff = mul i32 %si, 16
  %skp = getelementptr inbounds i8, ptr %pairs, i32 %soff
  %svp = getelementptr inbounds i8, ptr %skp, i32 8
  %cur_k = load i64, ptr %skp
  %cur_v = load i64, ptr %svp
  %sj0 = sub i32 %si, 1
  br label %sort_inner
sort_inner:
  %sj = phi i32 [ %sj0, %sort_pick ], [ %sj_dec, %sort_shift ]
  %j_ge0 = icmp sge i32 %sj, 0
  br i1 %j_ge0, label %sort_cmp, label %sort_ins
sort_cmp:
  %joff = mul i32 %sj, 16
  %jkp = getelementptr inbounds i8, ptr %pairs, i32 %joff
  %j_k = load i64, ptr %jkp
  %c = call i32 @vy_key_cmp(i64 %j_k, i64 %cur_k, i32 %key_kind)
  %gt0 = icmp sgt i32 %c, 0
  br i1 %gt0, label %sort_shift, label %sort_ins
sort_shift:
  %jvp = getelementptr inbounds i8, ptr %jkp, i32 8
  %j_v = load i64, ptr %jvp
  %j1 = add i32 %sj, 1
  %j1off = mul i32 %j1, 16
  %j1kp = getelementptr inbounds i8, ptr %pairs, i32 %j1off
  %j1vp = getelementptr inbounds i8, ptr %j1kp, i32 8
  store i64 %j_k, ptr %j1kp
  store i64 %j_v, ptr %j1vp
  %sj_dec = sub i32 %sj, 1
  br label %sort_inner
sort_ins:
  %ins_j = add i32 %sj, 1
  %insoff = mul i32 %ins_j, 16
  %inskp = getelementptr inbounds i8, ptr %pairs, i32 %insoff
  %insvp = getelementptr inbounds i8, ptr %inskp, i32 8
  store i64 %cur_k, ptr %inskp
  store i64 %cur_v, ptr %insvp
  %si_next = add i32 %si, 1
  br label %sort_outer
emit_prep:
  %olp = getelementptr inbounds i8, ptr %out, i32 4
  store i32 %len, ptr %olp
  %odp = getelementptr inbounds i8, ptr %out, i32 12
  %odata = load ptr, ptr %odp
  %want_v_b = icmp ne i32 %want_vals, 0
  %k_str = icmp eq i32 %key_kind, 1
  %v_str_eq = icmp eq i32 %val_kind, 2
  %v_list = icmp sge i32 %val_kind, 100
  %v_str = or i1 %v_str_eq, %v_list
  %elem_is_str = select i1 %want_v_b, i1 %v_str, i1 %k_str
  %elem_kind = select i1 %want_v_b, i32 %val_kind, i32 2
  br label %emit_loop
emit_loop:
  %ei = phi i32 [ 0, %emit_prep ], [ %ei_next, %emit_next ]
  %edone = icmp eq i32 %ei, %len
  br i1 %edone, label %emit_free, label %emit_step
emit_step:
  %eoff = mul i32 %ei, 16
  %ekp = getelementptr inbounds i8, ptr %pairs, i32 %eoff
  %evp = getelementptr inbounds i8, ptr %ekp, i32 8
  %ek = load i64, ptr %ekp
  %ev = load i64, ptr %evp
  %chosen = select i1 %want_v_b, i64 %ev, i64 %ek
  br i1 %elem_is_str, label %emit_ret_s, label %emit_wr
emit_ret_s:
  %esi = trunc i64 %chosen to i32
  %esp = inttoptr i32 %esi to ptr
  call void @vy_heap_retain_kind(ptr %esp, i32 %elem_kind)
  br label %emit_wr
emit_wr:
  call void @vy_list_write_slot(ptr %odata, i32 %ei, i32 %out_elem_size, i64 %chosen)
  %ei_next = add i32 %ei, 1
  br label %emit_next
emit_next:
  br label %emit_loop
emit_free:
  call void @vy_free(ptr %pairs)
  br label %done
done:
  ret ptr %out
}}
"#,
        f_ptr = f_ptr,
        f_len = f_len,
        oom_ptr = oom_ptr,
        oom_len = oom_len,
        miss_ptr = miss_ptr,
        miss_len = miss_len
    );
}
