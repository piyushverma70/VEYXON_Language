use veyxon_interp::run_source;
use veyxon_syntax::parse;
use veyxon_tensor::live_bytes;
use veyxon_vm::run_program_in_vm;

const TENSOR_PROGRAM: &str = r#"
use tensor

a: Tensor<f32> = tensor.zeros([2, 3])
b: Tensor<f32> = tensor.ones([2, 3])
c = tensor.add(a, b)
show c
show tensor.shape(c)
show tensor.rank(c)
show tensor.numel(c)
show tensor.dtype(c)
show tensor.sum(c)
show tensor.at(c, [1, 2])

m: Tensor<f64> = tensor.full([2, 2], 1.5)
r = tensor.matmul(m, m)
show r
show tensor.sum(r)
show tensor.at(r, [0, 0])

f: Tensor<f64> = tensor.from_list([0.1, 0.2, 0.30000000000000004], [3])
show f
g: Tensor<f32> = tensor.to_f32(f)
show g
h: Tensor<f64> = tensor.to_f64(g)
show h

i: Tensor<i32> = tensor.from_list([-7, 2, 9, -4], [2, 2])
show tensor.add(i, i)
show tensor.sub(i, i)
show tensor.mul(i, i)
show tensor.div(i, i)
show tensor.reshape(i, [4])
show tensor.at(i, [1, 1])

l: Tensor<i32> = tensor.full([2, 2], 5)
show tensor.mul(l, i)
show "sum={tensor.sum(c)}"

var alias = c
d = tensor.sub(c, alias)
show d
e: Tensor<f32> = tensor.ones([1])
show tensor.add(a, b)
show e
"#;

#[test]
fn m811_interp_vm_tensor_parity_errors_and_zero_live_bytes() {
    assert_eq!(live_bytes(), 0);
    let interp_out = run_source("tensor_api.vy", TENSOR_PROGRAM).expect("interpreter run");
    let prog = parse("tensor_api.vy", TENSOR_PROGRAM).expect("parse");
    let vm_out = run_program_in_vm("tensor_api.vy", &prog).expect("vm run");
    assert_eq!(interp_out, vm_out, "Interpreter/VM tensor output mismatch");
    assert_eq!(
        interp_out,
        vec![
            "Tensor(shape=[2, 3], dtype=f32, [1.0, 1.0, 1.0, 1.0, 1.0, 1.0])",
            "[2, 3]",
            "2",
            "6",
            "f32",
            "6.0",
            "1.0",
            "Tensor(shape=[2, 2], dtype=f64, [4.5, 4.5, 4.5, 4.5])",
            "18.0",
            "4.5",
            "Tensor(shape=[3], dtype=f64, [0.1, 0.2, 0.30000000000000004])",
            "Tensor(shape=[3], dtype=f32, [0.1, 0.2, 0.3])",
            "Tensor(shape=[3], dtype=f64, [0.10000000149011612, 0.20000000298023224, 0.30000001192092896])",
            "Tensor(shape=[2, 2], dtype=i32, [-14, 4, 18, -8])",
            "Tensor(shape=[2, 2], dtype=i32, [0, 0, 0, 0])",
            "Tensor(shape=[2, 2], dtype=i32, [49, 4, 81, 16])",
            "Tensor(shape=[2, 2], dtype=i32, [1, 1, 1, 1])",
            "Tensor(shape=[4], dtype=i32, [-7, 2, 9, -4])",
            "-4",
            "Tensor(shape=[2, 2], dtype=i32, [-35, 10, 45, -20])",
            "sum=6.0",
            "Tensor(shape=[2, 3], dtype=f32, [0.0, 0.0, 0.0, 0.0, 0.0, 0.0])",
            "Tensor(shape=[2, 3], dtype=f32, [1.0, 1.0, 1.0, 1.0, 1.0, 1.0])",
            "Tensor(shape=[1], dtype=f32, [1.0])",
        ]
    );
    assert_eq!(
        live_bytes(),
        0,
        "all tensor buffers must be freed after Interpreter drop"
    );
    drop(prog);
    assert_eq!(
        live_bytes(),
        0,
        "all tensor buffers must be freed after VM drop"
    );

    let error_cases = [
        (
            "use tensor\na: Tensor<i32> = tensor.full([1], 2147483647)\nb: Tensor<i32> = tensor.ones([1])\nshow tensor.add(a, b)\n",
            "R005",
        ),
        (
            "use tensor\na: Tensor<i32> = tensor.from_list([1], [1])\nz: Tensor<i32> = tensor.zeros([1])\nshow tensor.div(a, z)\n",
            "R006",
        ),
        (
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nb: Tensor<f64> = tensor.ones([2, 2])\nshow tensor.matmul(a, b)\n",
            "R033",
        ),
        (
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nshow tensor.reshape(a, [4])\n",
            "R034",
        ),
        (
            "use tensor\na: Tensor<i32> = tensor.ones([2])\nshow tensor.at(a, [2])\n",
            "R034",
        ),
        (
            "use tensor\na: Tensor<f32> = tensor.full([1], 0.1)\nshow a\n",
            "R032",
        ),
        (
            "use tensor\na: Tensor<f32> = tensor.from_list([1, 2], [2])\nshow a\n",
            "R032",
        ),
        (
            "use tensor\na: Tensor<f64> = tensor.ones([2, 3])\nb: Tensor<f64> = tensor.ones([3, 2])\nshow tensor.add(a, b)\n",
            "R030",
        ),
    ];

    for (i, (src, expected_code)) in error_cases.iter().enumerate() {
        let label = format!("tensor_err_{}.vy", i);
        let interp_err = run_source(&label, src).expect_err("interp should fail");
        assert_eq!(
            interp_err[0].code, *expected_code,
            "interp code for case {}",
            i
        );
        assert_eq!(
            live_bytes(),
            0,
            "interp error path leaked tensor buffers for case {}",
            i
        );

        let p = parse(&label, src).expect("parse error case");
        let vm_err = run_program_in_vm(&label, &p).expect_err("vm should fail");
        assert_eq!(vm_err[0].code, *expected_code, "vm code for case {}", i);
        assert_eq!(
            live_bytes(),
            0,
            "vm error path leaked tensor buffers for case {}",
            i
        );
    }
}
