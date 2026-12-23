use tensor

var a: Tensor<i32> = tensor.ones([32, 32])
var b: Tensor<i32> = tensor.full([32, 32], 3)
var e: Tensor<f64> = tensor.full([16, 16], 1.5)
var c: Tensor<i32> = tensor.zeros([32, 32])
var d: Tensor<i32> = tensor.zeros([32, 32])
var m: Tensor<f64> = tensor.zeros([16, 16])
var r: Tensor<f64> = tensor.zeros([256])
var i = 0
var isum = 0
var fsum = 0.0
while i < 100
    c = tensor.add(a, b)
    d = tensor.mul(c, b)
    m = tensor.matmul(e, e)
    r = tensor.reshape(m, [256])
    isum = isum + tensor.sum(d)
    fsum = fsum + tensor.sum(r)
    i = i + 1
end
show isum
show fsum
