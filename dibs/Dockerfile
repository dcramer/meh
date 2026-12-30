FROM node:24-alpine AS build
WORKDIR /app
COPY package.json package-lock.json .npmrc ./
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY tsconfig.json ./
COPY src src
RUN npm run build:node

FROM node:24-alpine
WORKDIR /app
COPY public public
COPY --from=build /app/dist/node.js dist/node.js
RUN echo '{"type":"module"}' > package.json && mkdir /data && chown node:node /data
USER node
ENV NODE_ENV=production ADDRESS=0.0.0.0 DATA_FOLDER=/data
VOLUME /data
EXPOSE 8787
CMD ["node", "dist/node.js"]
