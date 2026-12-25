# DBTerm Linux 快速上手

## 安装

从项目 GitHub Releases 下载 Linux x64 安装包：

- Debian / Ubuntu：下载 `DBTerm-v<版本>-linux-x86_64.deb`，在文件所在目录运行：

  ```bash
  sudo apt install ./DBTerm-v<版本>-linux-x86_64.deb
  ```

  安装完成后，可从应用启动器打开 DBTerm。

- AppImage：下载 `DBTerm-v<版本>-linux-x86_64.AppImage`，在文件所在目录运行：

  ```bash
  chmod +x DBTerm-v<版本>-linux-x86_64.AppImage
  ./DBTerm-v<版本>-linux-x86_64.AppImage
  ```

AppImage 仍依赖系统提供的桌面运行库。若启动时报 WebKitGTK 相关错误，请按当前发行版文档安装 WebKitGTK 4.1 运行库。不同 Linux 发行版的兼容情况可能不同。

## 添加数据库连接

1. 在左侧连接面板点击新增连接，选择数据库类型。
2. 填写主机、端口、用户名、数据库等信息，点击测试连接。
3. 保存连接后，展开连接即可浏览数据库对象并打开 SQL 编辑器。
4. 需要外部驱动的类型，可在设置中的驱动管理页面按应用提示安装或指定驱动。DuckDB、达梦 DM8、部分 SQL Server/ODBC 场景需要额外驱动配置。

## 打开 SSH 或本地终端

在左侧面板添加 SSH 连接或本地终端会话。SSH 连接可继续使用终端、SFTP 和隧道等功能。已有 SSH 配置迁移步骤见[连接迁移指南](./connection-migration.md)。

## Linux 桌面依赖

`.deb` 包由系统包管理器安装；使用 AppImage 时，系统需要兼容的 GTK/WebKitGTK 桌面运行环境。若应用无法启动，请先确认发行版版本和 WebKitGTK 4.1 运行库，再查看应用日志和发行版的软件包说明。
