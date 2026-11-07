# Spike D java runner. Build context: spikes/.cache/code-examples-java.
# Resolves all build and test dependencies into /root/.m2, then drops the
# build copy. No test is executed here (-Dtest matches nothing).
#
# The pinned pom has junit-jupiter-api but no junit-jupiter-engine, so
# surefire 2.22.2 selects its JUnit 3 provider (fetched here so the
# prescribed `mvn -Dtest=EmbeddedSigningTest test` fails for its real reason
# offline). /deps/junit-console.jar (JUnit Platform Console Standalone 1.8.2,
# matching the managed jupiter-api 5.8.2) runs the same compiled tests.
FROM docker.io/library/maven:3-eclipse-temurin-17
RUN command -v curl >/dev/null || (apt-get update -qq && apt-get install -y -qq curl >/dev/null)
COPY pom.xml checkstyle.xml /build/
COPY src /build/src
RUN cd /build && mvn -B -q test-compile \
 && mvn -B -q dependency:build-classpath -Dmdep.outputFile=/tmp/cp.txt \
 && mvn -B -q -Dtest=NoSuchSpikeTest -DfailIfNoTests=false test \
 && mvn -B -q dependency:get -Dartifact=org.apache.maven.surefire:surefire-junit3:2.22.2 \
 && mvn -B -q dependency:copy -Dartifact=org.junit.platform:junit-platform-console-standalone:1.8.2 -DoutputDirectory=/deps \
 && mv /deps/junit-platform-console-standalone-1.8.2.jar /deps/junit-console.jar \
 && mvn -B -q dependency:tree -Dincludes=com.docusign:docusign-esign-java -DoutputFile=/deps-tree.txt \
 && grep -o 'docusign-esign-java:jar:[^:]*' /deps-tree.txt | sed 's/:jar:/ /' > /deps/SDK_VERSION \
 && rm -rf /build /deps-tree.txt /tmp/cp.txt
