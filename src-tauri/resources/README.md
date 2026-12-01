本目录随安装包打包。

- `remote-config.json`：远端下载地址的内置默认值（编译期嵌入）。运行时如存在
  `<应用配置目录>/remote-config.json`，以该文件为准，用于不发版替换下载地址。
- `mdroids-agent.jar`：由 `agent/build.sh` 生成，WiFi 加速备份使用；缺失时该功能不可用。
