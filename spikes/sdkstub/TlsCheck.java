// Spike D: runtime TLS check for the JVM's default SSLContext (Review Focus 5).
// Run as `java -Djavax.net.ssl.trustStore=... TlsCheck.java <url>`.
public class TlsCheck {
    public static void main(String[] a) throws Exception {
        var c = (javax.net.ssl.HttpsURLConnection) new java.net.URL(a[0]).openConnection();
        System.out.println("java HttpsURLConnection ok, HTTP " + c.getResponseCode());
    }
}
