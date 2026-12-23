// Tests for the VEYXON playground interpreter (veyxon.js).
// Run: node playground/test.mjs   (exit code 1 if anything fails)
import { createRequire } from "node:module";
const Veyxon = createRequire(import.meta.url)("./veyxon.js");

let passed = 0, failed = 0;
function check(name, source, expectedOutput) {
  const r = Veyxon.run(source);
  const ok = r.error === null &&
    JSON.stringify(r.output) === JSON.stringify(expectedOutput);
  if (ok) { passed++; }
  else {
    failed++;
    console.log(`FAIL ${name}\n  expected: ${JSON.stringify(expectedOutput)}` +
      `\n  got:      ${JSON.stringify(r.output)}` +
      (r.error ? `\n  error:    ${r.error}` : ""));
  }
}
function checkError(name, source, pattern, line) {
  const r = Veyxon.run(source);
  const ok = r.error !== null && pattern.test(r.error) &&
    (line === undefined || r.error.startsWith(`Line ${line}:`));
  if (ok) { passed++; }
  else {
    failed++;
    console.log(`FAIL ${name}\n  expected error matching ${pattern}` +
      (line ? ` on line ${line}` : "") +
      `\n  got: output=${JSON.stringify(r.output)} error=${r.error}`);
  }
}

// Basics: show, immutable + var declarations, interpolation, comments
check("hello", `
# a comment
name = "Piyush"
age: i32 = 22
var score = 100
score = score + 5
show "Hello, {name}"
show "Age {age}, score {score}"
show score
`, ["Hello, Piyush", "Age 22, score 105", "105"]);

check("immutable keyword", `
immutable pi = 3
show pi
`, ["3"]);

checkError("immutable reassign", `x = 5\nx = 6`, /immutable/, 2);
checkError("undefined variable", `show missing`, /not defined/, 1);
checkError("string plus number", `show "n=" + 5`, /interpolation/, 1);

// Arithmetic, comparison, logic (with short-circuit)
check("arithmetic", `
show 2 + 3 * 4
show (2 + 3) * 4
show 10 / 3
show 10.5 / 2
show 10 % 3
show -5 + 2
show 3 > 2
show 3 == 3.0
show "a" + "b"
`, ["14", "20", "3", "5.25", "1", "-3", "true", "true", "ab"]);

check("logic", `
age = 20
has_id = true
show age >= 18 and has_id
show not false
show false and (10 / 0 == 0)
show true or (10 / 0 == 0)
`, ["true", "true", "false", "true"]);

checkError("division by zero", `show 1 / 0`, /Division by zero/, 1);
checkError("non-bool condition", `if 5\n    show "x"\nend`, /true or false/, 1);

// if / else if / else
check("else if chain", `
age = 20
if age < 13
    show "Child"
else if age < 18
    show "Teenager"
else if age < 60
    show "Adult"
else
    show "Senior"
end
`, ["Adult"]);

// Loops: repeat, while, for ranges, break/continue
check("repeat + while", `
repeat 3 times
    show "hi"
end
var count = 1
while count <= 3
    show count
    count = count + 1
end
`, ["hi", "hi", "hi", "1", "2", "3"]);

check("for ranges", `
for i in 1..4
    show i
end
for j in 1..=3
    show j
end
for k in 5..5
    show "never"
end
`, ["1", "2", "3", "1", "2", "3"]);

check("break continue", `
for n in 1..8
    if n == 2
        continue
    end
    if n == 5
        break
    end
    show n
end
`, ["1", "3", "4"]);

checkError("infinite loop stopped", `
while true
    var x = 1
end
`, /too long/);

// Functions: params with types, return annotation, recursion, closure
check("functions", `
function add(a: i32, b: i32) -> i32
    return a + b
end
function fact(n)
    if n <= 1
        return 1
    end
    return n * fact(n - 1)
end
show add(10, 20)
show fact(5)
show "Sum: {add(1, 2)}"
`, ["30", "120", "Sum: 3"]);

checkError("wrong arg count", `
function add(a, b)
    return a + b
end
show add(1)
`, /expects 2 argument/, 5);

checkError("missing end", `
if true
    show "x"
`, /missing its closing 'end'/, 2);

// Lists: index, length, push/pop, loop over list, nested
check("lists", `
use list
numbers = [10, 20, 30]
show numbers[0]
show numbers[2]
show list.length(numbers)
show length(numbers)
show numbers.length
var names = ["Alice", "Bob"]
list.push(names, "Charlie")
show names
show list.pop(names)
for n in numbers
    show n
end
grid = [[1, 2], [3, 4]]
show grid[1][0]
`, ["10", "30", "3", "3", "3", '["Alice", "Bob", "Charlie"]', "Charlie",
    "10", "20", "30", "3"]);

checkError("index out of bounds", `xs = [1, 2]\nshow xs[5]`, /out of bounds/, 2);

// Math module via use and via import
check("math", `
use math
show math.abs(-7)
show math.min(10, 4)
show math.max(10, 4)
show math.sqrt(25)
show math.pow(2, 10)
`, ["7", "4", "10", "5", "1024"]);

check("import math", `
import math
show math.abs(-3.5)
`, ["3.5"]);

checkError("math without import", `show math.abs(-1)`, /use math/, 1);
checkError("unknown module", `use http`, /not available/, 1);

// Structs: fields, constructor, method with self, field assignment
check("struct", `
struct Point
    x: i32
    y: i32
    function length_squared(self)
        return self.x * self.x + self.y * self.y
    end
    function move(self, dx, dy)
        self.x = self.x + dx
        self.y = self.y + dy
    end
end
p = Point(3, 4)
show p.x
show p.y
show p.length_squared()
p.move(1, 1)
show p
show p == Point(4, 5)
`, ["3", "4", "25", "Point(x: 4, y: 5)", "true"]);

checkError("struct wrong field count", `
struct Point
    x: i32
    y: i32
end
p = Point(3)
`, /expects 2 argument/);

checkError("struct unknown field", `
struct Point
    x: i32
end
p = Point(3)
show p.z
`, /no field 'z'/, 6);

// Error handling: return error, is error, .message, is not error
check("error handling", `
function divide(a, b)
    if b == 0
        return error "cannot divide by zero"
    end
    return a / b
end
r = divide(10, 0)
if r is error
    show "Failed: {r.message}"
else
    show r
end
ok = divide(10, 2)
if ok is not error
    show ok
end
show r
`, ["Failed: cannot divide by zero", "5", "error: cannot divide by zero"]);

// Block comments and escapes
check("block comment + escapes", `
#= multi
   line =#
show "a\\tb"
show "literal \\{brace\\}"
`, ["a\tb", "literal {brace}"]);

// A small end-to-end program
check("fizzbuzz", `
for i in 1..=6
    if i % 15 == 0
        show "FizzBuzz"
    else if i % 3 == 0
        show "Fizz"
    else if i % 5 == 0
        show "Buzz"
    else
        show i
    end
end
`, ["1", "2", "Fizz", "4", "Buzz", "Fizz"]);

// v1.2.2 string helpers (string module is new in the playground)
check("string helpers", `
use string
show string.trim("  hello veyxon  ")
show string.reverse("veyxon")
show string.reverse("a🚀b")
show string.starts_with("veyxon", "vey")
show string.starts_with("veyxon", "xon")
show string.ends_with("veyxon", "xon")
show string.ends_with("veyxon", "vey")
show string.replace("one two one", "one", "three")
show string.replace("hello", "", "x")
show string.replace("hello", "z", "x")
`, ["hello veyxon", "noxyev", "b🚀a", "true", "false", "true", "false",
    "three two three", "hello", "hello"]);

check("import string", `
import string
show string.trim("  hi  ")
`, ["hi"]);

checkError("string without import", `show string.trim(" hi ")`, /use string/, 1);
checkError("string.trim wrong type", `use string\nshow string.trim(5)`, /needs a string/, 2);
checkError("string.replace wrong arg count", `use string\nshow string.replace("a", "b")`, /expects 3 argument/, 2);
checkError("string unknown function", `use string\nshow string.trin(" hi ")`, /string has no function 'trin'/, 2);

// v1.2.2 list helpers: reverse is in place, contains uses value equality
check("list reverse + contains", `
use list
var numbers = [1, 2, 3]
list.reverse(numbers)
show numbers
list.reverse(numbers)
show numbers
show list.contains(numbers, 2)
show list.contains(numbers, 9)
show list.contains(["a", "b"], "b")
show list.contains([[1, 2]], [1, 2])
var empty = []
list.reverse(empty)
show empty
show list.contains(empty, 1)
`, ["[3, 2, 1]", "[1, 2, 3]", "true", "false", "true", "true", "[]", "false"]);

checkError("list.reverse wrong type", `use list\nlist.reverse(5)`, /list.reverse needs a list/, 2);
checkError("list.contains wrong type", `use list\nshow list.contains(5, 5)`, /list.contains needs a list/, 2);

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);
