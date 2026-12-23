# Reads one line from the terminal and greets the user.
# Run it with: veyxon examples/stdlib/io_input.vy
use io
use convert

name = io.input("Your name: ")
age_text = io.input("Your age: ")
age = convert.to_int(age_text)
show "Hello {name}, you are {age} years old."
