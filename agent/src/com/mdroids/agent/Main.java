package com.mdroids.agent;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;

/**
 * MDroids 备份 agent。由电脑经 adb 以 app_process 启动（shell 用户权限）：
 *
 *   CLASSPATH=/data/local/tmp/mdroids-agent.jar app_process / com.mdroids.agent.Main <port> <token>
 *
 * 只依赖 java.*，监听所有网卡，供电脑经 WiFi 直连拉取文件。
 * 生命周期：stdin(adb shell 连接) 关闭即退出；另有空闲 10 分钟超时兜底。
 *
 * 协议（按行，UTF-8）：
 *   C: <token>              S: OK | ERR auth
 *   C: LIST <abs path>      S: 多行 "F\t<size>\t<mtimeMillis>\t<abs path>" / "D\t0\t<mtimeMillis>\t<abs path>"，以 "END" 结束；失败 "ERR <msg>"
 *   C: GET <abs path>       S: "OK <size>\n" + 正好 size 字节；失败 "ERR <msg>"
 *   C: QUIT
 */
public final class Main {
    private static final long IDLE_TIMEOUT_MS = 10 * 60 * 1000L;
    private static volatile long lastActivity = System.currentTimeMillis();

    public static void main(String[] args) throws Exception {
        if (args.length < 2) {
            System.out.println("usage: Main <port> <token>");
            return;
        }
        final int port = Integer.parseInt(args[0]);
        final String token = args[1];

        Thread stdinWatcher = new Thread(new Runnable() {
            public void run() {
                try {
                    while (System.in.read() != -1) {
                        // 丢弃
                    }
                } catch (IOException ignored) {
                }
                System.exit(0);
            }
        });
        stdinWatcher.setDaemon(true);
        stdinWatcher.start();

        Thread idleWatcher = new Thread(new Runnable() {
            public void run() {
                while (true) {
                    try {
                        Thread.sleep(30_000);
                    } catch (InterruptedException ignored) {
                    }
                    if (System.currentTimeMillis() - lastActivity > IDLE_TIMEOUT_MS) {
                        System.exit(0);
                    }
                }
            }
        });
        idleWatcher.setDaemon(true);
        idleWatcher.start();

        ServerSocket server = new ServerSocket(port);
        server.setReuseAddress(true);
        System.out.println("READY " + port);
        System.out.flush();

        while (true) {
            final Socket s = server.accept();
            lastActivity = System.currentTimeMillis();
            Thread t = new Thread(new Runnable() {
                public void run() {
                    handle(s, token);
                }
            });
            t.setDaemon(true);
            t.start();
        }
    }

    private static void handle(Socket s, String token) {
        try {
            s.setTcpNoDelay(true);
            InputStream in = new BufferedInputStream(s.getInputStream());
            OutputStream out = new BufferedOutputStream(s.getOutputStream(), 256 * 1024);
            String first = readLine(in);
            if (first == null || !first.equals(token)) {
                writeLine(out, "ERR auth");
                out.flush();
                s.close();
                return;
            }
            writeLine(out, "OK");
            out.flush();

            String line;
            while ((line = readLine(in)) != null) {
                lastActivity = System.currentTimeMillis();
                if (line.startsWith("LIST ")) {
                    File root = new File(line.substring(5));
                    if (!root.exists()) {
                        writeLine(out, "ERR not found");
                    } else {
                        walk(root, out, 0);
                        writeLine(out, "END");
                    }
                    out.flush();
                } else if (line.startsWith("GET ")) {
                    sendFile(new File(line.substring(4)), out);
                    out.flush();
                } else if (line.equals("QUIT")) {
                    break;
                } else {
                    writeLine(out, "ERR unknown command");
                    out.flush();
                }
            }
        } catch (IOException ignored) {
        } finally {
            try {
                s.close();
            } catch (IOException ignored) {
            }
        }
    }

    private static void walk(File f, OutputStream out, int depth) throws IOException {
        if (depth > 64) {
            return;
        }
        if (f.isFile()) {
            writeLine(out, "F\t" + f.length() + "\t" + f.lastModified() + "\t" + f.getAbsolutePath());
            return;
        }
        if (!f.isDirectory()) {
            return;
        }
        writeLine(out, "D\t0\t" + f.lastModified() + "\t" + f.getAbsolutePath());
        File[] children = f.listFiles();
        if (children == null) {
            return;
        }
        // 跳过符号链接目录，避免环。父路径本身可能经过链接（如 /sdcard -> /storage/self/primary），
        // 因此比较「子项真实路径」与「父目录真实路径 + 子项名」，而不是与子项的绝对路径比较
        String parentCanonical = f.getCanonicalPath();
        for (File c : children) {
            if (c.isDirectory() && !c.getCanonicalPath().equals(new File(parentCanonical, c.getName()).getPath())) {
                continue;
            }
            walk(c, out, depth + 1);
        }
    }

    private static void sendFile(File f, OutputStream out) throws IOException {
        if (!f.isFile() || !f.canRead()) {
            writeLine(out, "ERR unreadable");
            return;
        }
        FileInputStream fis;
        try {
            fis = new FileInputStream(f);
        } catch (IOException e) {
            writeLine(out, "ERR " + e.getMessage());
            return;
        }
        long size = f.length();
        writeLine(out, "OK " + size);
        byte[] buf = new byte[256 * 1024];
        long remaining = size;
        try {
            while (remaining > 0) {
                int n = fis.read(buf, 0, (int) Math.min(buf.length, remaining));
                if (n < 0) {
                    break;
                }
                out.write(buf, 0, n);
                remaining -= n;
                lastActivity = System.currentTimeMillis();
            }
        } finally {
            fis.close();
        }
        // 文件在传输中被截断时补零，保证协议长度一致
        while (remaining > 0) {
            int n = (int) Math.min(buf.length, remaining);
            java.util.Arrays.fill(buf, 0, n, (byte) 0);
            out.write(buf, 0, n);
            remaining -= n;
        }
    }

    private static String readLine(InputStream in) throws IOException {
        ByteArrayOutputStream bos = new ByteArrayOutputStream(128);
        int b;
        while ((b = in.read()) != -1) {
            if (b == '\n') {
                break;
            }
            if (b != '\r') {
                bos.write(b);
            }
        }
        if (b == -1 && bos.size() == 0) {
            return null;
        }
        return new String(bos.toByteArray(), StandardCharsets.UTF_8);
    }

    private static void writeLine(OutputStream out, String s) throws IOException {
        out.write((s + "\n").getBytes(StandardCharsets.UTF_8));
    }
}
