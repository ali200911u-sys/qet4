#!/bin/bash
cd /home/ameen/qtoom/QOS-OS/qet4
qemu-system-x86_64 -cdrom target/x86_64-qet4/debug/qet4.iso -m 256M -display none -no-reboot -no-shutdown -d int -D qemu.log &
QEMU_PID=$!
sleep 2
kill $QEMU_PID
cat qemu.log | grep -A 20 "check_exception" || cat qemu.log | tail -n 50
