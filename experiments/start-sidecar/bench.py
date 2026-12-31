# bench.py <folder with bins/aot, corpus and host-target>
import subprocess, sys, statistics as st
T=sys.argv[1]; H=T+"/host-target/release/start-sidecar-host"
V={"bun main.ts":["bun","src/main.ts"],"aot":[T+"/bins/aot"],"rust 1 thread":["native","1"],"rust 8 threads":["native","8"]}
print(f"{'':16}{'files':>6}{'ready':>7}{'total':>7}{'cpu':>7}{'MB':>6}{'calls':>7}{'err':>5}")
for n in (1,20,100,437):
    runs={k:[] for k in V}
    for r in range(7 if n<437 else 4):
        for k,c in V.items():
            o=subprocess.run([H,T+"/corpus",str(n),"-",*c],capture_output=True,text=True)
            if o.returncode==0: runs[k].append([float(x) for x in o.stdout.split()])
    for k,rs in runs.items():
        if not rs: print(k,"failed"); continue
        m=[st.median(x) for x in zip(*rs)]
        print(f"{k:16}{n:6}"+"".join(f"{x:{w}.0f}" for x,w in zip(m,(7,7,7,6,7,5))))
