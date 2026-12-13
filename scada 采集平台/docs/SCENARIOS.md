# 场景配置说明

rust-scada 的演示数据由每个点位的 `[tags.sim]` 参数驱动。新增场景 = 新增一个 TOML 配置，不需要改代码。

## 1. 内置场景

| 场景 | 文件 | 设备 | 点位数 | 报警数 | 典型用途 |
| --- | --- | --- | ---: | ---: | --- |
| 水处理站 | `configs/water.toml` | 水处理 PLC（Modbus TCP） | 12 | 6 | 水厂、污水站、泵站 |
| 光伏储能 + 柴发微电网 | `configs/pv-microgrid.toml` | 光储柴微网网关（Modbus TCP） | 14 | 7 | 海外园区、工厂微电网 |
| 智慧大棚 | `configs/greenhouse.toml` | 大棚环境网关（Modbus TCP） | 12 | 6 | 农业物联网、温室 |
| 制造产线 | `configs/factory.toml` | 产线能源网关（Modbus TCP） | 12 | 6 | 制造业设备监控、空压站 |

运行：

```bash
cargo run -p scada-server -- --demo --config configs/water.toml
cargo run -p scada-server -- --demo --config configs/pv-microgrid.toml
cargo run -p scada-server -- --demo --config configs/greenhouse.toml
cargo run -p scada-server -- --demo --config configs/factory.toml
```

## 2. 新增场景模板

```toml
[site]
name = "我的场景"
code = "SITE-01"
location = "现场"
scenario = "water"        # UI 画面：water / pv_microgrid / greenhouse / factory

[historian]
backend = "sqlite"
path = "data/my-site.db"

[[devices]]
id = "plc_1"
name = "1# PLC"
protocol = "modbus_tcp"
host = "127.0.0.1"
port = 5020
unit_id = 1

[[tags]]
id = "temperature"
name = "温度"
unit = "°C"
register = 0
data_type = "i16"
scale = 0.1
decimals = 1
device_id = "plc_1"
group = "环境"
[tags.sim]
base = 25.0
amplitude = 5.0
period_s = 120.0
noise = 0.3
min = 0.0
max = 100.0

[[alarms]]
id = "temperature_high"
tag_id = "temperature"
name = "温度高"
level = "warning"
condition = "high"
threshold = 30.0
delay_ms = 3000
deadband = 1.0
```

关键规则：

1. `register` 是 **0 基址**（不是 40001 这种 1 基址）。
2. `data_type`：`u16` / `i16` / `u32` / `f32`，寄存器按大端解析。
3. 工程值 = `原始值 * scale + offset`。
4. 单设备配置时，`device_id` 可以省略（自动归属到唯一设备）；多设备必须显式写。
5. `[tags.sim]` 只在 `--demo` 时生效，生产配置可以删掉。
6. `scenario` 控制 Web UI 使用哪套工艺画面。

## 3. 各场景点位清单

### 水处理站

原水池液位、进水流量、出水流量、出水压力、1#/2#泵电流、1#/2#泵转速、1#泵电机温度、出水 pH、电导率、管网压力。

### 光伏储能 + 柴发微电网

| 分组 | 点位 |
| --- | --- |
| 光伏 | 光伏发电功率、直流母线电压、光伏电流 |
| 储能 | 电池 SOC、电池电压、电池电流、电池温度、PCS 功率 |
| 并网 | 并网功率、电网频率、功率因数 |
| 负荷 | 负载功率 |
| 柴发 | 柴发功率、柴发油位 |

报警：电池 SOC 低、电池温度高、电网频率高/低、柴发油位低、光伏直流母线过压、负载功率高。

### 智慧大棚

空气温度、空气湿度、CO₂ 浓度、光照强度、土壤湿度、土壤温度、灌溉水 pH、水肥 EC、风机转速、水肥泵状态、阀门开度、灌溉流量。

报警：棚内温度高/低、空气湿度高、土壤湿度低、灌溉水 pH 偏高、水肥 EC 偏高。

### 制造产线

总进线功率、总进线电流、母线电压、空压机压力、空压机排气温度、压缩空气流量、产线速度、主轴振动、电机温度、OEE、不良率、产线运行状态。

报警：空压机压力低、空压机排气温度高、主轴振动高、电机温度高、OEE 偏低、不良率偏高。