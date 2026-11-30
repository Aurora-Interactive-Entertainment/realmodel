import React,{useEffect,useState} from "react";
import {getVersion} from "@tauri-apps/api/app";
import {invoke} from "@tauri-apps/api/core";

const CHECK_INTERVAL_MS=6*60*60*1000;

export function AppUpdate({busy}:{busy:boolean}) {
  const [version,setVersion]=useState("");
  const [ready,setReady]=useState("");
  const [error,setError]=useState("");
  const [working,setWorking]=useState(false);
  const [attempt,setAttempt]=useState(0);

  useEffect(()=>{void getVersion().then(setVersion).catch(()=>{});},[]);
  useEffect(()=>{
    if(busy || ready) return;
    let active=true;
    async function prepare() {
      setWorking(true);
      setError("");
      try {
        const next=await invoke<string|null>("prepare_app_update");
        if(active && next) setReady(next);
      } catch(e) {if(active) setError(String(e));}
      finally {if(active) setWorking(false);}
    }
    void prepare();
    const timer=window.setInterval(()=>setAttempt(n=>n+1),CHECK_INTERVAL_MS);
    return ()=>{active=false;window.clearInterval(timer);};
  },[busy,ready,attempt]);

  async function restart() {
    setWorking(true);
    setError("");
    try {await invoke("restart_for_update");}
    catch(e) {setError(String(e));}
    finally {setWorking(false);}
  }
  return <div className="flex flex-wrap items-center gap-2 text-xs">
    {version&&<span className="font-mono text-slate-400">v{version}</span>}
    <button disabled={busy||working} onClick={ready?restart:()=>setAttempt(n=>n+1)}
      title={busy?"任务结束后可更新":ready?"现在重启应用，或稍后再点击":"从 GitHub Release 检查正式版"}
      className="rounded px-2 py-1 text-indigo-300 hover:bg-indigo-500/15 disabled:text-slate-500">
      {ready?`重启并使用 v${ready}`:busy?"更新已暂缓":working?"正在检查更新…":error?"重试更新":"检查更新"}
    </button>
    {error&&<span role="status" className="max-w-xs break-words text-amber-300">{error}</span>}
  </div>;
}
