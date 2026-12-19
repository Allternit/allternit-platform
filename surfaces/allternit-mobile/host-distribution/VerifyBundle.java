import java.io.OutputStream;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.jar.JarFile;

// Reading to EOF triggers verification by the JDK. Pin the approved upload certificate.
class VerifyBundle {
    public static void main(String[] args) throws Exception {
        boolean manifest = false;
        try (var bundle = new JarFile(Path.of(args[0]).toFile(), true)) {
            var entries = bundle.entries();
            while (entries.hasMoreElements()) {
                var file = entries.nextElement();
                if (file.isDirectory() || file.getName().matches("(?i)META-INF/(MANIFEST.MF|[^/]+[.](SF|RSA|DSA|EC))")) continue;
                try (var data = bundle.getInputStream(file)) { data.transferTo(OutputStream.nullOutputStream()); }
                var signers = file.getCodeSigners();
                if (signers == null || signers.length != 1) throw new SecurityException("Missing or ambiguous bundle signature");
                var cert = signers[0].getSignerCertPath().getCertificates().get(0);
                var fingerprint = MessageDigest.getInstance("SHA-256").digest(cert.getEncoded());
                if (!HexFormat.of().formatHex(fingerprint).equalsIgnoreCase(args[1]))
                    throw new SecurityException("Unexpected Android signing certificate");
                if (file.getName().equals("base/manifest/AndroidManifest.xml")) manifest = true;
            }
        }
        if (!manifest) throw new SecurityException("Missing base manifest");
    }
}
