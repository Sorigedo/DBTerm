// Actual WKWebView RSS; isolated storage, synthetic database IPC, no saved data.
import Cocoa
import WebKit
func processes() -> [[String:Any]] {
 let p=Process();p.executableURL=URL(fileURLWithPath:"/bin/ps");p.arguments=["-axo","pid=,ppid=,rss=,comm="]
 let pipe=Pipe();p.standardOutput=pipe;try! p.run();let data=pipe.fileHandleForReading.readDataToEndOfFile();p.waitUntilExit()
 return String(data:data,encoding:.utf8)!.split(separator:"\n").compactMap{line in
  let v=line.split(maxSplits:3,whereSeparator:{$0==" "||$0=="\t"});guard v.count==4,let pid=Int(v[0]),let parent=Int(v[1]),let rss=Int(v[2])else{return nil};return["pid":pid,"parent":parent,"rssKiB":rss,"command":String(v[3])]
 }
}
final class Probe:NSObject,WKScriptMessageHandler {
 let view:WKWebView;let window:NSWindow;let existing:Set<Int>;var owned=Set<Int>();var ended=false
 override init(){
 existing=Set(processes().compactMap{$0["pid"] as? Int})
 let config=WKWebViewConfiguration();config.websiteDataStore = .nonPersistent()
 view=WKWebView(frame:NSRect(x:0,y:0,width:1280,height:850),configuration:config)
 window=NSWindow(contentRect:NSRect(x:0,y:0,width:1280,height:850),styleMask:[.titled,.closable],backing:.buffered,defer:false)
 super.init();config.userContentController.add(self,name:"probe")
 let errors="window.addEventListener('error',e=>webkit.messageHandlers.probe.postMessage({stage:'failed',error:e.message,ok:false}));window.addEventListener('unhandledrejection',e=>webkit.messageHandlers.probe.postMessage({stage:'failed',error:String(e.reason),ok:false}));"
 config.userContentController.addUserScript(WKUserScript(source:errors,injectionTime:.atDocumentStart,forMainFrameOnly:true))
 window.title="DBTerm isolated memory measurement";window.contentView=view;window.makeKeyAndOrderFront(nil)
 view.load(URLRequest(url:URL(string:CommandLine.arguments[1])!))
 DispatchQueue.main.asyncAfter(deadline:.now()+420){self.finish(false)}
 }
 func userContentController(_ controller:WKUserContentController,didReceive message:WKScriptMessage){
 guard var report=message.body as? [String:Any]else{return}
 let snapshot=processes()
 if report["stage"] as? String == "baseline" {owned=Set(snapshot.filter{p in !existing.contains(p["pid"] as! Int) && (p["command"] as! String).contains("com.apple.WebKit")}.compactMap{$0["pid"] as? Int})}
 report["processes"]=snapshot.filter{p in let pid=p["pid"] as! Int;return pid==Int(getpid()) || owned.contains(pid)}
 let data=try! JSONSerialization.data(withJSONObject:report,options:[.sortedKeys]);print(String(data:data,encoding:.utf8)!);fflush(stdout)
 if let ok=report["ok"]as? Bool{finish(ok)}
 }
 func finish(_ ok:Bool){guard !ended else{return};ended=true;view.stopLoading();window.close();exit(ok ? 0:1)}
}
let app=NSApplication.shared;app.setActivationPolicy(.accessory);let probe=Probe();app.run()
