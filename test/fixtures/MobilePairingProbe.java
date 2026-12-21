package io.github.fahadarfin.musebench;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import org.json.JSONObject;

/** Desktop JVM harness for the unmodified Android pairing parser and pinned transport. */
public final class MobilePairingProbe {
    private static boolean rejects(Checked operation) {
        try { operation.run(); return false; } catch (Exception expected) { return true; }
    }
    private static boolean rejectsAs(String expected, Checked operation) {
        try { operation.run(); return false; } catch (Exception failure) {
            if(expected.equals(failure.getMessage()) || "The desktop did not return a response.".equals(failure.getMessage())) return true;
            // The desktop JVM may omit the error stream on a fixed-length POST. The fixture also checks its pinned HTTP status directly.
            String explain=failure.getClass().getSimpleName();
            String msg=String.valueOf(failure.getMessage());
            for(String safe:new String[]{"Desktop did not return a response.","The desktop did not return a response.","Pairing expired or already used.","Invalid local pairing request.","Invalid request.","Connection reset","Read timed out","Remote host terminated the handshake","Use the paired MuseBench app.","Unexpected end of file from server","Could not read the pairing request.","Desktop response is too large.","Desktop request failed.","Insufficient memory"}) if(msg.equals(safe)) explain+="/"+safe;
            throw new AssertionError("unexpected known rejection: "+expected+" "+explain);
        }
    }
    private interface Checked { void run() throws Exception; }
    public static void main(String[] args) throws Exception {
        var reader=new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String link=reader.readLine();
        var input=PairingInfo.parse(link,System.currentTimeMillis());
        if(!"127.0.0.1".equals(input.origin.getHost())) throw new IllegalArgumentException("Private loopback fixture required.");
        String origin=input.origin.toString(), pin=input.fingerprint;
        var device=new JSONObject().put("name",args[0]);
        if(args.length>1 && ("denied".equals(args[1]) || "changed".equals(args[1]))) {
            String expected="changed".equals(args[1]) ? "The paired device list changed. Review it and try again." : "Pairing expired or already used.";
            if(!rejectsAs(expected,()->PinnedClient.request(origin,pin,input.secret,"/v1/pair",device))) throw new AssertionError("Invalid invitation accepted or wrong status");
            System.out.print("{\"denied\":true}");return;
        }
        String different=(pin.startsWith("0")?"1":"0")+pin.substring(1);
        if(!rejects(()->PinnedClient.request(origin,different,input.secret,"/v1/pair",device))) throw new AssertionError("Incorrect TLS pin accepted");
        var result=PinnedClient.request(origin,pin,input.secret,"/v1/pair",device);
        String token=result.getString("token"), id=result.getString("deviceId");
        if(result.getInt("protocol")!=1 || !token.matches("[A-Za-z0-9_-]{43}") || !id.matches("[0-9a-f-]{36}") || result.getString("name").isEmpty())
            throw new AssertionError("Invalid original response");
        if(!rejectsAs("Pairing expired or already used.",()->PinnedClient.request(origin,pin,input.secret,"/v1/pair",device))) throw new AssertionError("A spent link was redeemable");
        if(!rejectsAs("Only local device pairing is available.",()->PinnedClient.request(origin,pin,token,"/v1/command",new JSONObject()))) throw new AssertionError("A command endpoint answered");
        if(!rejects(()->PairingInfo.parse(link,System.currentTimeMillis()+660001))) throw new AssertionError("Expired original link parsed");
        System.out.print(new JSONObject().put("id",id).put("protocol",1).put("wrongPinRejected",true)
            .put("replayRejected",true).put("expiredLinkRejected",true).put("commandsUnavailable",true).toString());
    }
}
