# Проводка и логика, часть 1: проба, ядро и первые провода

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Красный сплав и 16 изолированных проводов работают в игре на стенах, полу и потолке, а сигнал считает граф с очередью событий.

**Architecture:** Чистое ядро `circuit-rules` хранит сети, силы источников и очередь. Мод `kubache_circuits` переводит блоки в граф и обратно. Клиент получает силы источников и считает яркость в шейдере.

**Tech Stack:** Rust 2024, mod API из `core/`, GLSL через `RenderPipeline`, Python для сборки дерева.

**Spec:** [2027-01-01-circuits-design.md](../specs/2027-01-01-circuits-design.md). Ссылки вида «§5.1» ведут туда.

## Что покрывает план

Шаги 0, 1 и 2 из §11. Остальные шаги получают свои планы после слияния этого:

| План | Содержание |
| --- | --- |
| 2 | кабели и каркасные провода |
| 3 | простые плитки и память в игре |
| 4 | время, счёт, случай, датчики, компаратор, два экрана |
| 5 | ячейки массива и кабельные плитки |
| 6 | ключ, очки, конструкции Create, рецепты, замеры всей базы |

Простые плитки уже есть в ядре (задача 5): без них нельзя проверить очередь. В игре они появятся в плане 3.

## Global Constraints

- Ветка `feature/circuits`, папка `D:/Projects/kubache-platform/kubache-mods-circuits`. Не пушить без просьбы владельца.
- Не читать и не копировать код Project: Red 1.7.10 (`7616a95`, RPSL). Образец только `origin/1.21.1` (`e631f983`, MIT).
- В публичный репозиторий не попадает ничего о закрытом сервере: адреса, настройки, миры.
- Правок в `core/` нет.
- Сборки только `--profile fast`. Сборка, игра и замеры через `tools/benchlock.py`.
- Форматировать только свои файлы (`rustfmt <файл>`), не `cargo fmt --all`.
- В ядре нет типов игры и нет `unsafe`.
- Сигнал 0–255, шаг −1, наружу `(сигнал + 16) / 17`, обычный уровень L даёт `17·L`, пыль даёт `уровень − 1`.
- Схемы считаются в `ServerTickEnd`; кругов обмена с миром за тик не больше 16.
- Сообщение коммита заканчивается строкой `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. Половина линии в выгруженном чанке, игрок строит у границы: старые связи через границу сохраняются (задача 2).
2. Линия длиннее 255 клеток: дальний конец гаснет, число не переполняется (задача 3).
3. Петля «провод, прочный блок, пыль» после выключения рычага гаснет и не держит сама себя (задача 8).
4. Два игрока в один тик ломают и ставят деталь на одном месте: нет дюпа и нет призрака в графе (задача 7).
5. Сервер упал между сохранением чанка и мира: после загрузки граф совпадает с блоками (задача 9).

## Файлы

| Файл | За что отвечает |
| --- | --- |
| `circuits/rules/src/geometry.rs` | стороны, места, повороты, соседи |
| `circuits/rules/src/wire.rs` | виды проводов и кто с кем соединяется |
| `circuits/rules/src/graph.rs` | детали, связи, пересборка сетей |
| `circuits/rules/src/net.rs` | источники, расстояния, сигнал |
| `circuits/rules/src/gate.rs` | правила плиток |
| `circuits/rules/src/queue.rs` | сроки |
| `circuits/rules/src/run.rs` | один тик |
| `circuits/rules/src/saved.rs` | байтовая запись схемы |
| `circuits/src/lib.rs` | хуки мода |
| `circuits/src/parts.rs` | детали в блочной сущности, формы |
| `circuits/src/place.rs` | поставить и снять |
| `circuits/src/world.rs` | входы и выходы |
| `circuits/src/saved.rs` | граф в данных Верхнего мира, сверка |
| `circuits/src/net.rs` | пакеты |
| `circuits/src/look.rs` | тёмная форма |
| `circuits/src/glow.rs` | слой свечения |
| `circuits/src/debug.rs` | команда `circuits_debug` |

## Рабочее дерево для игры

Делается один раз, в задаче 1:

```powershell
python D:/Projects/kubache-platform/kubache-mods-circuits/compose.py --engine D:/Projects/kubache-platform/kubache --out D:/Projects/kubache-platform/circuits-tree
```

`compose.py` берёт только коммиты. Чтобы не собирать дерево после каждой правки, `circuits-tree/mods/circuits` заменяют
связью (`New-Item -ItemType Junction`) с `kubache-mods-circuits/circuits`. Изменённые файлы `overlay/` копируют в дерево вручную.
В конце дерево собирают заново из коммитов.

---

### Task 1: Проба опор в игре

Черновик, в ветку `feature/circuits` не попадает. Ветка `spike/circuits`, worktree `../kubache-mods-circuits-spike`.
Тестов нет, итог: записанные числа и решение.

**Files:**
- Create: `docs/superpowers/specs/2027-01-01-circuits-spike.md` (в `feature/circuits`)

**Interfaces:**
- Produces: ответы на вопросы ниже. Задачи 7, 8 и 10 берут оттуда рабочий способ.

- [ ] **Step 1: Собрать черновой блок** `kubache_circuits:wiring` с `shapes_from_block_entity: true` и деталями на шести гранях, заданными командой. Подключение к игре повторяет `climate` (`overlay/crates/climate-builtin`, `overlay/game/src/main.rs`, `stage_create.py`).
- [ ] **Step 2: Проверить блок.** Наведение выбирает одну деталь. `on_destroyed_by_player` с ответом `Some(false)` оставляет блок, клиент не видит мигания. Луч с сервера (`level_clip`) попадает в ту же деталь, что видел игрок.
- [ ] **Step 3: Проверить сигнал.** `block_signal` отвечает разное на разные грани. При поднятом флаге чтения свои блоки дают 0. Петля «провод, камень, пыль» гаснет; записать, за сколько кругов.
- [ ] **Step 4: Собрать слой свечения.** Одна сетка `create_mesh` на секцию, буфер источников `create_storage_buffer`, отрисовка `draw_mesh` в `render_level_stage` на стадии `AfterOpaqueBlocks`. Жила лежит на 1/256 блока выше провода.
- [ ] **Step 5: Считать пересборки секций.** Тестовый обработчик `add_section_geometry` увеличивает счётчик на каждый вызов: движок зовёт его при каждой сборке секции.
- [ ] **Step 6: Замерить** под `benchlock --mode measure --game`: генератор на 1 000 клеток 10 секунд; 2 000 горящих клеток в кадре, по 5 прогонов с слоем и без. Окно игры впереди, `inactivityFpsLimit` равен `minimized`.

Ожидание: 0 пересборок, не больше 1 записи в буфер за смену, добавка к кадру не больше 0,5 мс.

- [ ] **Step 7: Проверить** слой с одним шейдерпаком и `block_entity_submit`: вызывается ли он каждый кадр у стоящих блоков и как это отключить, не потеряв вид на конструкции Create.
- [ ] **Step 8: Записать итог** в файл пробы: вопрос, что сделано, число, решение. Закоммитить этот файл в `feature/circuits`.
- [ ] **Step 9: Показать владельцу.** Если порог не выдержан или опора не держит, остановиться и вернуться к дизайну. Дальше только после его ответа.

---

### Task 2: Ядро: места, провода и связи

**Files:**
- Create: `circuits/rules/Cargo.toml` (по образцу `climate/rules/Cargo.toml`, имя `circuit-rules`, без зависимостей), `circuits/rules/src/lib.rs`, `geometry.rs`, `wire.rs`, `graph.rs`
- Modify: `check.py` (добавить `circuits/rules` к проверке `cargo metadata`)
- Test: модули `tests` в тех же файлах

**Interfaces:**
- Produces:

```rust
pub type Pos = [i32; 3];
#[repr(u8)] pub enum Side { Down, Up, North, South, West, East }
impl Side { pub const ALL: [Side; 6]; pub fn opposite(self) -> Side; pub fn step(self, p: Pos) -> Pos; }
/// Сторона, куда смотрит край `r` (0..4) детали на грани `face`. `r` и `r + 2` противоположны.
pub fn edge(face: Side, r: u8) -> Side;
pub enum Slot { Face(Side), Center }
pub struct Place { pub dim: u16, pub pos: Pos, pub slot: Slot }
pub enum Wire { RedAlloy, Insulated(u8) }
pub fn joins(a: Wire, b: Wire) -> bool;
pub enum Part { Wire(Wire), Gate(Gate) }        // Gate приходит из задачи 5
/// Можно ли обойти угол через этот блок: пуст он или нет. None: не загружен.
pub trait Surroundings { fn is_open(&self, dim: u16, pos: Pos) -> Option<bool>; }
pub struct Circuits;
impl Circuits {
    pub fn new() -> Self;
    pub fn set_part(&mut self, at: Place, part: Option<Part>, around: &dyn Surroundings);
    /// Блок рядом изменился: заново проверить углы у `at`.
    pub fn recheck(&mut self, at: Place, around: &dyn Surroundings);
    pub fn part(&self, at: Place) -> Option<&Part>;
    pub fn links(&self, at: Place) -> Vec<Place>;   // по возрастанию Place
}
```

- `edge` по таблице, строки идут по `face` от `Down` до `East`, столбцы `r = 0..4`:

```text
Down:  South West  North East
Up:    South East  North West
North: Up    East  Down  West
South: Up    West  Down  East
West:  Up    North Down  South
East:  Up    South Down  North
```

- [ ] **Step 1: Написать тесты геометрии**

```rust
#[test] fn opposite_edges_face_away() {
    for f in Side::ALL { for r in 0..4 {
        assert_eq!(edge(f, r).opposite(), edge(f, (r + 2) % 4));
        assert!(edge(f, r) != f && edge(f, r) != f.opposite());
    } }
}
```

- [ ] **Step 2: Написать тесты связей.** `Flat` ниже: тестовый `Surroundings`, который отвечает из `HashMap` и `Some(true)` по умолчанию.

```rust
#[test] fn wires_join_straight_inside_and_round_a_corner() {
    // пол [0,0,0] и пол [1,0,0]; пол и западная стена в одном блоке;
    // пол [0,1,0] и восточный бок блока [0,0,0], то есть место [1,0,0] Face(West)
    assert_eq!(links(floor(0,0,0)), [floor(1,0,0)]);
    assert_eq!(links(face([0,0,0], Side::Down)), [face([0,0,0], Side::West)]);
    assert_eq!(links(floor(0,1,0)), [face([1,0,0], Side::West)]);
}
#[test] fn a_block_in_the_way_closes_the_corner() {}        // [1,1,0] закрыт: связи нет
#[test] fn a_wire_part_on_that_edge_closes_the_corner() {}  // в [1,1,0] есть деталь на Down или West: связи нет
#[test] fn an_unloaded_corner_keeps_the_link_it_had() {}    // was Some(true), стало None, recheck: связь осталась
#[test] fn colours_join_only_their_own() {
    assert!(joins(Wire::RedAlloy, Wire::Insulated(3)));
    assert!(joins(Wire::Insulated(3), Wire::Insulated(3)));
    assert!(!joins(Wire::Insulated(3), Wire::Insulated(4)));
}
#[test] fn removing_a_part_removes_both_ends_of_its_links() {}
```

Пустые тела выше: имя и комментарий задают вход и единственное утверждение, исполнитель пишет их так же, как первый тест.

- [ ] **Step 3: Запустить** `cargo test --manifest-path circuits/rules/Cargo.toml`. Ожидание: не собирается, типов нет.
- [ ] **Step 4: Написать код.** Связи хранить у обеих клеток. Обход угла для края `r`: путь через `edge(face, r).step(pos)`, сосед в `face.step` от него, его грань `edge(face, r).opposite()`.
- [ ] **Step 5: Запустить ту же команду.** Ожидание: все тесты зелёные.
- [ ] **Step 6: Коммит** `Add the circuit graph: places, wires and their links`.

---

### Task 3: Ядро: сила живёт в сети

**Files:**
- Create: `circuits/rules/src/net.rs`
- Modify: `circuits/rules/src/graph.rs`

**Interfaces:**
- Consumes: `Circuits`, `Place`, `Surroundings`.
- Produces:

```rust
/// Вход извне: `edge` None для провода, Some(r) для входа плитки.
pub struct Port { pub at: Place, pub edge: Option<u8> }
pub struct SourceId(pub u32);
pub fn outside(signal: u8) -> u8;                 // (signal + 16) / 17
impl Circuits {
    pub fn set_input(&mut self, port: Port, strength: u8);
    pub fn signal(&self, at: Place) -> u8;        // считается при вызове
    pub fn sources(&self, at: Place) -> &[(SourceId, u8)];   // (источник, расстояние)
    pub fn strength(&self, source: SourceId) -> u8;
    /// Рядом есть блок, который принимает сигнал.
    pub fn watch(&mut self, at: Place, on: bool);
    /// Сколько клеток тронуто с прошлого вызова. Для тестов и `circuits_debug`.
    pub fn take_visits(&mut self) -> u64;
}
```

- [ ] **Step 1: Написать тесты**

```rust
#[test] fn strength_drops_by_one_a_step() {
    let mut c = line(300); c.set_input(port(0), 255);
    assert_eq!([0, 1, 10, 254, 255, 299].map(|i| c.signal(cell(i))), [255, 254, 245, 1, 0, 0]);
}
#[test] fn the_strongest_source_wins_by_distance() {
    let mut c = line(21); c.set_input(port(0), 100); c.set_input(port(20), 90);
    assert_eq!([0, 5, 15, 20].map(|i| c.signal(cell(i))), [100, 95, 85, 90]);
}
#[test] fn outside_levels() {
    assert_eq!([0, 1, 17, 18, 238, 239, 255].map(outside), [0, 1, 1, 2, 14, 15, 15]);
}
#[test] fn a_lever_flip_touches_no_wire() {
    let mut c = line(1000); c.set_input(port(0), 255); c.take_visits();
    c.set_input(port(0), 0); c.set_input(port(0), 255);
    assert_eq!(c.take_visits(), 0);
}
```

- [ ] **Step 2: Тест против эталона.** `random_edits_match_a_full_rebuild`: генератор случайных чисел с зерном внутри теста, 200 миров, в каждом 100 установок, снятий и смен входа в кубе 4×4×4. После каждой правки `signal` каждой клетки равен простому поиску в ширину по `links`, а граф равен графу, собранному заново из тех же деталей.
- [ ] **Step 3: Запустить тесты.** Ожидание: не собирается.
- [ ] **Step 4: Написать код.** Источник появляется при первом ненулевом входе и остаётся в сети до снятия клетки, поэтому повторный щелчок не обходит сеть. Установка клетки уточняет расстояния от неё, снятие пересчитывает свою сеть. Расстояния больше 254 не хранить.
- [ ] **Step 5: Запустить тесты.** Ожидание: зелёные, весь набор меньше минуты.
- [ ] **Step 6: Коммит** `Keep signal strength in the net, distance in the wire`.

---

### Task 4: Ядро: выходы и круги обмена

**Files:**
- Create: `circuits/rules/src/run.rs`

**Interfaces:**
- Consumes: `set_input`, `watch`, `signal`.
- Produces:

```rust
pub enum Change { Cell(Place, u8), Gate(Place) }   // u8: уровень 0..=15
impl Circuits {
    /// Первый круг тика: сроки, затем сети. Сообщает, что изменилось для мира.
    pub fn run(&mut self, now: u64) -> Vec<Change>;
    /// Следующие круги: только новые входы.
    pub fn settle(&mut self, now: u64) -> Vec<Change>;
    /// Источники, чья сила изменилась с прошлого вызова: для клиентов.
    pub fn take_strengths(&mut self) -> Vec<(SourceId, u8)>;
}
```

- [ ] **Step 1: Написать тесты**

```rust
#[test] fn only_watched_cells_report_and_only_a_new_level() {
    let mut c = line(40); c.watch(cell(39), true); c.set_input(port(0), 255);
    assert_eq!(c.run(1), [Change::Cell(cell(39), 13)]);      // 255 - 39 = 216, outside(216) = 13
    c.set_input(port(0), 254);
    assert_eq!(c.run(2), []);                                 // 215: уровень тот же, 13
}
#[test] fn a_quiet_circuit_of_ten_thousand_cells_costs_nothing() {
    let mut c = line(10_000); c.set_input(port(0), 255); c.run(0); c.take_visits();
    for now in 1..=200 { assert!(c.run(now).is_empty()); }
    assert_eq!(c.take_visits(), 0);
}
#[test] fn strengths_are_told_once() {}   // вход 0→255→0 за один тик: take_strengths пуст
```

- [ ] **Step 2: Запустить.** Ожидание: не собирается.
- [ ] **Step 3: Написать код.** У сети список потребителей; изменённая сеть проверяет только его. Последний сказанный уровень хранится у потребителя.
- [ ] **Step 4: Запустить.** Ожидание: зелёные.
- [ ] **Step 5: Коммит** `Report only the levels the world can see`.

---

### Task 5: Ядро: очередь и простые плитки

**Files:**
- Create: `circuits/rules/src/gate.rs`, `circuits/rules/src/queue.rs`
- Modify: `run.rs`, `graph.rs`

**Interfaces:**
- Produces:

```rust
pub enum Kind { Or, Nor, Not, And, Nand, Xor, Xnor, Buffer, Multiplexer, Pulse, Repeater }
pub struct Gate { pub kind: Kind, pub turn: u8, pub mode: u8 }     // turn 0..4
impl Gate { pub fn next_mode(self) -> Gate; pub fn inputs(self) -> u8; pub fn outputs(self) -> u8; }
impl Circuits { pub fn outputs(&self, at: Place) -> u8; }           // биты краёв r, уже с поворотом
```

Края до поворота: 0 перёд, 1 право, 2 зад, 3 лево. Поворот: край мира `(r + turn) % 4`. Правила из `SimpleGatePart.java`, `i` это биты входа:

| Плитка | Входы | Выходы | Включено, когда |
| --- | --- | --- | --- |
| Or, Nor | `!mode << 1 & 0xE` | 1 | `i != 0`; Nor наоборот |
| And, Nand | `!mode << 1 & 0xE` | 1 | `i ==` маска входов; Nand наоборот |
| Not | 4 | `!((mode & 1) << 1 \| (mode & 2) >> 1 \| (mode & 4) << 1) & 0xB` | `i == 0` |
| Buffer | 4 | `!((mode & 1) << 1 \| (mode & 2) << 2) & 0xB` | `i != 0` |
| Xor, Xnor | 0xA | 1 | края 1 и 3 различны; Xnor наоборот |
| Multiplexer | 0xE | 1 | край 2 включён: край 3, иначе край 1 |
| Pulse | 4 | 1 | фронт входа: сразу, на 2 тика |
| Repeater | 4 | 1 | `i != 0`, задержка по `mode`: 2, 4, 6, 8, 16, 32, 64, 128, 256 |

Режимы Or, Nor, And, Nand, Not идут 0→1→2→4→5→6→3→0; Buffer 0→1→2→3→0; у Repeater 9 режимов по кругу; у остальных один.

- [ ] **Step 1: Написать тесты таблиц.** `every_simple_gate_follows_its_table`: все 16 сочетаний входов, все режимы, все 4 поворота. Ожидание вычисляется отдельной табличной функцией теста, а не кодом `gate.rs`.
- [ ] **Step 2: Написать тесты времени**

```rust
// trace(kind, mode, входы (тик, вкл)) -> [(тик, выход вкл)]
#[test] fn delays() {
    assert_eq!(trace(Kind::Buffer, 0, &[(10, true), (20, false)]), [(12, true), (22, false)]);
    assert_eq!(trace(Kind::Buffer, 0, &[(10, true), (11, false)]), []);               // короче задержки
    assert_eq!(trace(Kind::Repeater, 1, &[(10, true), (11, false)]), [(14, true), (18, false)]); // растягивает
    assert_eq!(trace(Kind::Pulse, 0, &[(10, true)]), [(10, true), (12, false)]);
}
#[test] fn a_not_fed_by_itself_flips_every_two_ticks() {}        // 20 тиков: смены в 2, 4, ... 20
#[test] fn gates_of_one_tick_do_not_see_each_other() {}          // цепь из двух Buffer: смены в 12 и 14
#[test] fn the_order_of_parts_changes_nothing() {}               // 50 перестановок порядка установки, один итог
#[test] fn a_late_run_catches_up() {}                            // run(100) после run(10): срок 12 сработал
```

- [ ] **Step 3: Запустить.** Ожидание: не собирается.
- [ ] **Step 4: Написать код** по §5.2 и §5.3. Очередь: `BTreeMap<u64, Vec<Place>>`, места внутри тика по возрастанию. Плитка читает вход без потери шага: сигнал соседней клетки больше 0. Выход плитки: источник силой 255.
- [ ] **Step 5: Запустить.** Ожидание: зелёные, включая тесты задач 2–4.
- [ ] **Step 6: Коммит** `Run simple gates from a queue of deadlines`.

---

### Task 6: Ядро: сохранение

**Files:**
- Create: `circuits/rules/src/saved.rs`

**Interfaces:**
- Produces:

```rust
pub struct Broken(pub String);
impl Circuits {
    /// Запись на каждую схему. Неизменённая схема возвращает готовую запись. Первый байт: версия 1.
    pub fn encode(&mut self) -> Vec<std::sync::Arc<[u8]>>;
    pub fn decode(records: &[&[u8]]) -> (Circuits, Vec<Broken>);
}
```

- [ ] **Step 1: Написать тесты**

```rust
#[test] fn a_loaded_circuit_goes_on_as_if_never_stopped() {}  // не-петля и повторитель: остановка на каждом тике 0..40, трасса та же
#[test] fn an_untouched_circuit_is_not_encoded_again() {}     // Arc::ptr_eq для второй схемы, пока меняется первая
#[test] fn a_broken_record_loses_only_itself() {}             // обрезанная запись среди трёх: две целы, один Broken, нет паники
#[test] fn random_bytes_never_panic() {}                      // 10 000 случайных записей
```

- [ ] **Step 2: Запустить.** Ожидание: не собирается.
- [ ] **Step 3: Написать код.** Сохранять детали, связи, силы входов, состояние и сроки плиток. Расстояния не сохранять: они собираются заново. Связи нужны, потому что соседний чанк может быть не загружен.
- [ ] **Step 4: Запустить.** Ожидание: зелёные.
- [ ] **Step 5: Коммит** `Save circuits one record each`.

---

### Task 7: Мод: блок, установка и поломка

**Files:**
- Create: `circuits/src/lib.rs`, `parts.rs`, `place.rs`, `debug.rs`; `circuits/data/kubache_circuits/sunrise/block/wiring.json`, `sunrise/item/*.json` (17 предметов); `circuits/assets/kubache_circuits/{blockstates,items,lang}/`; `overlay/crates/circuits-builtin/Cargo.toml`; `overlay/game/circuits-builtin.toml`; `LICENSES/ProjectRed-MIT.txt`
- Modify: `compose.py` (префикс `circuits/`), `check.py`, `README.md`, `LICENSE.md`, `overlay/Cargo.toml`, `overlay/Cargo.lock`, `overlay/game/Cargo.toml`, `overlay/game/src/main.rs`, `overlay/tools/stage_create.py`

**Interfaces:**
- Consumes: `Circuits::set_part`, `recheck`, итог пробы.
- Produces:

```rust
pub struct Parts { pub faces: [Option<Part>; 6], pub center: Option<Part> }
impl Parts {
    pub fn read(data: &Compound) -> Parts; pub fn write(&self, data: &mut Compound);
    pub fn outline(&self) -> Vec<[f64; 6]>;
    /// Деталь, в которую попал луч; координаты внутри блока.
    pub fn hit(&self, point: [f64; 3]) -> Option<Slot>;
}
pub fn put(host: &mut dyn ServerHost, level: LevelRef, at: Pos, slot: Slot, part: Part) -> Result<(), Refused>;
pub fn take(host: &mut dyn ServerHost, level: LevelRef, at: Pos, slot: Slot, drop: bool) -> Option<Part>;
pub enum Refused { Taken, NoSupport, NotLoaded, Blocked }
```

Предметы: `kubache_circuits:red_alloy_wire` и `kubache_circuits:<цвет>_insulated_wire` для 16 цветов. Провод: выделение высотой 2/16 у красного сплава и 3/16 у изолированного, столкновений нет. Прочность и опора: §4.1.

- [ ] **Step 1: Написать тесты без игры**: `parts_survive_their_data`, `unknown_part_data_is_skipped_not_lost` (непонятная деталь пишется обратно как была), `a_ray_hits_the_part_it_looks_at` (по точке на каждой из шести граней), `every_item_has_a_name_in_both_languages`, `every_item_has_a_model`, `two_changes_at_one_place_give_one_item` (два `take` подряд: один `Some`; два `put`: второй `Taken`).
- [ ] **Step 2: Запустить** в дереве игры `cargo test -p circuits --lib`. Ожидание: не собирается.
- [ ] **Step 3: Подключить мод** по образцу климата. Имя пакета `circuits`, `id = "kubache_circuits"`, `capabilities = ["registries"]`, `mod-api` с `features = ["testing"]` для тестов.
- [ ] **Step 4: Написать установку и поломку.** `put` и `take` проверяют место в момент записи: второй игрок получает `Taken` или `None`. Предмет выпадает ровно там, где `take` вернул `Some`. В творческом режиме предмет не выпадает. Последняя деталь убирает блок. Пропала опора (`neighbor_changed`): `take` с выпадением.
- [ ] **Step 5: Добавить `circuits_debug`**: `info` (клетки, сети, плитки, тронутые клетки за последние 200 тиков), `at <x y z>` (детали, связи, сигнал), `check` (граф против блоков загруженных чанков, число расхождений).
- [ ] **Step 6: Запустить тесты.** Ожидание: зелёные. Также `python check.py`: `Extension manifests and rule workspace OK`.
- [ ] **Step 7: Проверить в игре** (`benchlock --mode shared --game`): поставить на шесть граней, сломать среднюю деталь, убрать опору, взорвать, затопить, сломать и поставить двумя игроками в один тик. После каждого `circuits_debug check` отвечает 0, счёт предметов сходится.
- [ ] **Step 8: Коммит** `Place red alloy and insulated wires on any face of a block`.

---

### Task 8: Мод: граница с обычным редстоуном

**Files:**
- Create: `circuits/src/world.rs`
- Modify: `circuits/src/lib.rs`

**Interfaces:**
- Consumes: `set_input`, `watch`, `run`, `settle`, `Change`.
- Produces:

```rust
pub fn note(dimension: &str, pos: Pos);                // из neighbor_changed
pub fn server_tick(host: &mut dyn ServerHost, now: u64);
pub fn answer(dimension: &str, pos: Pos, face: Side, direct: bool) -> i32;  // для block_signal
```

- [ ] **Step 1: Написать тесты** на чистую функцию чтения входа. `read_input(around: &dyn Around, pos, face, wire) -> u8`, где `Around` отвечает, что за блок рядом и какой у него сигнал:

```rust
#[test] fn a_lever_gives_full_strength() {}                    // уровень 15 → 255
#[test] fn dust_gives_its_level_less_one() {}                  // пыль 15 → 14, пыль 1 → 0
#[test] fn a_solid_block_is_read_without_dust_and_our_wires() {} // камень: пыль 15 сверху и рычаг 7 сбоку → 119
#[test] fn insulated_wire_ignores_what_it_is_not_joined_to() {}
#[test] fn red_alloy_reads_the_block_under_it() {}             // блок-источник под проводом 15 → 255
```

- [ ] **Step 2: Тест выхода** `answer_per_face`: красный сплав на полу даёт слабый сигнал в стороны и вверх, сильный вниз; изолированный только в соединённые стороны; во время чтения ответ 0.
- [ ] **Step 2а: Тест петли** `a_loop_through_dust_dies_out`: поддельный мир из камня и пыли вокруг провода, рычаг включён и снят, сигнал 0 не позже чем за 16 кругов.
- [ ] **Step 3: Запустить.** Ожидание: не собирается.
- [ ] **Step 4: Написать код** по §5.5. В `ServerTickEnd`, если `world_running`: прочитать отмеченные места, `run`, оповестить соседей, затем до 16 кругов `settle`. Остаток перенести на следующий тик и увеличить счётчик `circuits_debug info`. Соседей оповещать через `level_update_neighbors`; под красным сплавом ещё и соседей нижнего блока.
- [ ] **Step 5: Запустить тесты.** Ожидание: зелёные.
- [ ] **Step 6: Проверить в игре**: рычаг и лампа через 20 проводов; пыль до и после провода; повторитель, поршень, факел; 15 блоков подряд; аналоговый рычаг Create с уровнями 1, 7 и 15; петля «провод, камень, пыль» гаснет после рычага; схема в Нижнем мире работает, когда все игроки в Верхнем.
- [ ] **Step 7: Коммит** `Exchange redstone between the circuit graph and the world`.

---

### Task 9: Мод: сохранение и сверка

**Files:**
- Create: `circuits/src/saved.rs`
- Modify: `circuits/src/lib.rs`, `circuits/src/parts.rs`

**Interfaces:**
- Consumes: `encode`, `decode`, `Parts`.
- Produces: `pub fn load(host)`, `pub fn store(host) -> bool`, `pub fn compare(host, level, chunk: [i32; 2]) -> u32` (число исправлений).

Вложение `kubache_circuits:graph` в `Holder::Level` Верхнего мира. Внутри: таблица имён измерений для `dim: u16`, список записей схем, номер версии. Шаблон записи с повтором: `climate/src/saved.rs` и `state.rs`.

- [ ] **Step 1: Написать тесты**: `compare_adds_what_only_the_block_has`, `compare_removes_what_only_the_graph_has`, `compare_keeps_signals_of_parts_that_agree`, `an_unknown_dimension_is_kept_as_it_was`.
- [ ] **Step 2: Запустить.** Ожидание: не собирается.
- [ ] **Step 3: Написать код.** Очистить граф прошлого мира при `server_about_to_start`, читать в `level_load` Верхнего мира (раньше мир не открыт, первый чанк грузится позже), писать в `world_save_start` и `server_stopping`. Сверка по `chunk_load`. После загрузки чанка выходы его клеток объявляются соседям один раз.
- [ ] **Step 4: Запустить тесты.** Ожидание: зелёные.
- [ ] **Step 5: Проверить в игре**: перезапуск с горящей линией; линия через границу чанков с одним выгруженным; `save-all flush`, правка, убийство процесса, запуск, `circuits_debug check` отвечает 0. Свою игру останавливать по номеру процесса, который запустили.
- [ ] **Step 6: Записать** размер и время записи графа на 10 000 клеток в отчёт задачи 11.
- [ ] **Step 7: Коммит** `Keep circuits through unloads, restarts and crashes`.

---

### Task 10: Клиент: провод и свечение

**Files:**
- Create: `circuits/src/look.rs`, `glow.rs`, `net.rs`; `circuits/assets/kubache_circuits/shaders/`, модели и текстуры
- Modify: `circuits/src/lib.rs`, `ASSETS.md`

**Interfaces:**
- Consumes: `sources`, `strength`, `take_strengths`, итог пробы.
- Produces: `ToClient<Glow>` (чанк, клетки, пары «источник, расстояние») и `ToClient<Strengths>` (список «источник, сила»).

- [ ] **Step 1: Написать тесты**: `glow_formula_matches_the_core` (1 000 случайных наборов пар: функция упаковки плюс повтор формулы шейдера на Rust равны `Circuits::signal`), `over_sixteen_sources_send_the_ready_signal`, `a_flip_sends_one_source` (линия 1 000 клеток: один пакет, одна пара), `packets_survive_their_bytes`, `a_player_out_of_sight_is_told_nothing`.
- [ ] **Step 2: Запустить.** Ожидание: не собирается.
- [ ] **Step 3: Нарисовать текстуры** своими пикселями, 16×16: медно-красная жила, 16 цветных оболочек. Происхождение записать в `ASSETS.md`. Картинку показать владельцу до следующего шага.
- [ ] **Step 4: Написать `look.rs`.** Модели через `set_block_extra_models`, вызов только при смене деталей или связей.
- [ ] **Step 5: Написать `glow.rs`** способом, который подтвердила проба. Пришли данные чанка: собрать сетку секции. Пришла сила: одна запись `write_range`. Выход из мира и перезагрузка ресурсов освобождают сетки и буферы.
- [ ] **Step 6: Запустить тесты.** Ожидание: зелёные.
- [ ] **Step 7: Проверить в игре**: все грани и углы, день и ночь, вход второго игрока, перезагрузка ресурсов (F3+T), смена измерения, отлёт дальше 64 блоков. Сделать снимки.
- [ ] **Step 8: Коммит** `Draw wires still and light them on the GPU`.

---

### Task 11: Приёмка

**Files:**
- Create: `docs/circuits-report.md`

- [ ] **Step 1: Собрать чистое дерево** из коммитов в новую папку (`compose.py`), собрать `cargo build --profile fast -p kubache --features slim-title` через `benchlock --mode shared`, прогнать `cargo test -p circuits --lib` и `cargo test --manifest-path mods/circuits/rules/Cargo.toml`. После `cargo test` пересобрать игру: тесты перезаписывают exe.
- [ ] **Step 2: Повторить проверки в игре** из задач 7–10 на выделенном сервере с двумя игроками.
- [ ] **Step 3: Замерить** (`--mode measure --game`): покой на 10 000 клеток, генератор из обычных повторителей на линии 1 000 клеток, FPS с 2 000 горящих клеток. Сравнить с тем же миром без проводов.
- [ ] **Step 4: Написать отчёт**: ответ по каждому пункту `docs/create-port/sim-pipeline.md` движка, числа с условиями замера, что не проверено.
- [ ] **Step 5: Запустить** `cargo clippy` для двух новых пакетов. Ожидание: без предупреждений.
- [ ] **Step 6: Коммит** `Report the first wires against the SIM checklist`. Слияние в `main` и отправка на GitHub: только по слову владельца.
