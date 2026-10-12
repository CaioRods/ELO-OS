# Elo — Language Reference (v0.5)

Elo is the language of Elo OS: readable like Swift, small enough for an AI to write without
mistakes, with home automation and time built in. Blocks are defined by indentation (4 spaces).

Status: ✅ implemented in `compiler/` (interpreter) · 🔜 planned

---

## 1. Values and variables ✅

```elo
let name = "Caio"          // constant
var count = 0              // variable
count += 1                 // += -= *= /=
let ratio: Num = 0.5       // annotations are checked; without one the type is inferred
```

| Type | Examples |
|---|---|
| `Num` | `42`, `3.14`, `1_000_000` |
| `Text` | `"Hello, {name}!"` — interpolation accepts any expression |
| `Bool` | `true`, `false` |
| `Nil` | `nil` |
| `List` | `[1, 2, 3]`, `[]` |
| `Map` | `["Bedroom": 23, "Living": 25]`, `[:]` |
| `Range` | `0..<10` (exclusive), `1...5` (inclusive) |

**Value semantics** (like Swift): assigning or passing a list, map or struct makes a copy.
`let` makes the whole value immutable — fields, items and mutating methods included.

## 2. Control flow ✅

```elo
if temp > 28
    print("hot")
else if temp < 18
    print("cold")
else
    print("ok")

for room in rooms          // lists, ranges, text (characters), maps (keys)
    print(room)

for i in 0..<10
    if i % 2 == 0
        continue
    print(i)

while count < 3
    count += 1             // break / continue work in both loops
```

## 3. Functions and closures ✅

```elo
fn greet(who: Text) -> Text
    return "Hello, {who}!"

greet(who: "Caio")         // labels are optional and checked against parameter names

let double = { x in x * 2 }
let hot = temps.filter { $0 > 25 }        // $0, $1 shorthand
let names = list.map { $0.uppercased() }.joined(", ")
```

Closures capture the variables around them.

## 4. Structs ✅

```elo
struct Device
    let name: Text
    let room: Text
    var on: Bool = false       // default value

    fn turn(on: Bool)
        self.on = on

var lamp = Device(name: "LED", room: "Bedroom")   // memberwise init
lamp.turn(on: true)
```

## 5. Enums and match ✅

```elo
enum Mode
    case cool, heat, fan, auto

match mode
    case .cool
        print("cooling")
    case .heat, .auto          // several patterns
        print("heating")
    else
        print("fan")

match temp
    case 0..<18
        print("cold")          // ranges as patterns
```

A `match` without `else` that finds no case is an error.

## 6. Optionals ✅

```elo
let sensor = rooms["Garage"] ?? 0       // missing map keys give nil
print(device?.name ?? "none")           // ?. stops at nil
let n = num("42") ?? 0                  // num() gives nil for invalid text
```

## 7. Time and reactions ✅

```elo
after 3 min
    casa.bedroom.led.color = blue

every 10 min times 3
    check()

when temperature > 28          // runs each time the condition becomes true
    casa.bedroom.ac.on(temp: 23)
```

`elo run file.elo --fast` simulates the clock instantly.

## 8. Built-ins ✅

- Functions: `print text num type round floor ceil abs sqrt min max range`
- List: `count isEmpty first last` · `append insert remove(at:) map filter reduce forEach sorted reversed contains joined sum`
- Text: `count isEmpty` · `uppercased lowercased trimmed split contains hasPrefix hasSuffix replacing reversed`
- Map: `count isEmpty keys values` · `contains removeValue`, `map[key] = v`

## 9. Static checking ✅ (v0.3)

`elo check file.elo` reads the whole program before it runs and lists **every** problem it can
prove; `elo run` refuses to start a program with errors (`--no-check` skips it).

- Undefined names (with "did you mean"), wrong argument count or labels
- Type mismatches: annotations, arguments, returns, math, comparisons, conditions
- Unknown fields/members/enum cases, `let` values or fields being changed
- Functions with a return type that do not return on every path
- `match` on an enum that misses cases; `match` on other values without `else`
- Possibly-nil values used directly (`Num?` + `Num`) with a hint to use `??`

Typing is gradual: unannotated values are inferred, unknown ones are `Any`. Swift spellings
are accepted: `Int`/`Double` → `Num`, `String` → `Text`, `Void` → `Nil`.

## 10. Engines ✅ (v0.4)

`elo run` compiles the program to **bytecode** and runs it on the Elo VM: variables are
numbered slots, calls to known functions are direct, ranges are walked lazily, and a peephole
pass fuses common patterns (`n - 1`, `i < 10`, `a + b`) into single superinstructions.
The VM covers the whole language — structs, enums, maps, `match`, closures, `?.` and the time
statements (`after`, `every`, `when`). The only thing left to the tree-walking interpreter is a
function or type declared *inside* another function; `--engine` shows which one ran.

| Benchmark (`examples/bench.elo`) | Interpreter | VM |
|---|---|---|
| `fib(27)` | 247 ms | 21 ms |
| loop, 1M iterations | 86 ms | 39 ms |
| filter + map, 100k items | 82 ms | 26 ms |
| 20k structs into a map | 25 ms | 19 ms |

Flags: `--vm` (require the VM), `--tree` (force the interpreter), `--engine` (show which ran).
Every example must print the same on both engines. `ELO_DUMP=1` prints the bytecode.
## 11. Views ✅ (v0.5)

A `view` describes a screen, SwiftUI-style. ELO UI draws it and sends interactions back.

```elo
view Bedroom
    state acOn = true          // screen state (a variable the whole program can use)
    state temp = 23

    VStack(spacing: 16)
        Toggle("Air conditioner", value: $acOn)     // $ = two-way binding
        if acOn                                       // if / for build the tree
            Slider("Temperature", value: $temp, min: 16, max: 30, unit: "°C")
        Button("Sleep mode", style: .primary)        // a Button's block is its action
            acOn = true
            temp = 22
```

Open it with `elo-ui --app file.elo`. The view is re-evaluated after every change, so the screen
always reflects the state; `when` reacts to changes made from the screen too.

| Component | Arguments |
|---|---|
| `VStack`, `HStack` | `spacing:` + children |
| `Text` | text, `style: .title / .headline / .caption` |
| `Section`, `Divider`, `Spacer` | title / — / `height:` |
| `Toggle`, `Checkbox` | label, `value: $bool` |
| `Slider` | label, `value: $num`, `min:`, `max:`, `unit:` |
| `Stepper` | label, `value: $num` |
| `Segmented` | list of options, `value: $index` |
| `Button` | label, `style: .primary / .secondary / .destructive / .glass / .plain`, action block |
| `Spinner`, `Progress` | — / a number 0…1 (or nothing: indeterminate) |

The checker validates views: unknown components, undefined or constant bindings, conditions.
## 12. Errors for humans and AIs ✅

```
error: rooms.elo:12: 'x' is a 'let' field of Device
  hint: declare the field with 'var' to change it
```

`--json` prints the same as `{"error":true,"line":12,"message":...,"hint":...}` so an AI can
fix its own code. Unknown names suggest the closest match (`prnt` → did you mean `print`?).

---

## Roadmap to Swift level

| Version | What | Why |
|---|---|---|
| ~~v0.3~~ ✅ | Static type checker (annotations enforced, inference) | Catch errors before running; needed for speed |
| ~~v0.4~~ ✅ | Bytecode VM with superinstructions — the whole language | Up to 12× faster |
| ~~v0.5~~ ✅ | `view` / `state` / bindings — ELO UI declarative syntax | SwiftUI-style apps running in ELO UI |
| **v0.6** | Modules and packages (`use casa`, `use ui`) | Real projects and the Elo OS standard library |
| **v0.7** | `async` / `await`, tasks | Network, devices, AI calls without blocking |
| **v0.8** | Native compiler (Cranelift for dev, LLVM for release) | C/Rust-level speed, small binaries, no VM on device |
| **v0.9** | Declared effects: `app "X" needs casa.luzes, net` | OS-enforced permissions — key for the system AI |
| **v1.0** | Stable language, LSP for editors, formatter | Daily use for all Elo OS apps |
